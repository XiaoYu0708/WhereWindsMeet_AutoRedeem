//! Win32 輔助：視窗資訊、畫面擷取、模擬鍵盤滑鼠、剪貼簿、權限。改寫自 QuickExit 的 win.rs。
//! 只用一般的 SendInput 與 BitBlt，不讀寫遊戲記憶體、不注入。

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::ptr::null_mut;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, GlobalFree, ERROR_ALREADY_EXISTS, HWND, POINT, RECT, SYSTEMTIME,
};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, SRCCOPY,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber,
    OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT,
};
use windows_sys::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowThreadProcessId, MessageBoxW,
    SetCursorPos, WindowFromPoint, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOWNORMAL,
};

use crate::screen::Frame;

/// 遊戲的執行檔名稱。固定寫死：輸入絕不能送到其他程式
pub const GAME_EXE: &str = "wwm.exe";

/// 本程式送出的模擬輸入都帶這個標記，Hook 據此忽略自己送的事件
pub const INJECT_TAG: usize = 0x5244_4D48; // "RDMH"

pub fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub fn sleep_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

pub fn local_time() -> SYSTEMTIME {
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut st) };
    st
}

// ---------------------------------------------------------------- 視窗

/// 視窗工作區（不含標題列與邊框）在螢幕上的位置與大小
#[derive(Clone, Copy, Debug)]
pub struct ClientArea {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// 視窗控制代碼（以整數保存，方便跨執行緒）
pub type Window = usize;

pub fn client_area(w: Window) -> Result<ClientArea, String> {
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        let mut pt = POINT { x: 0, y: 0 };
        if GetClientRect(w as HWND, &mut rc) == 0 || ClientToScreen(w as HWND, &mut pt) == 0 {
            return Err("讀不到遊戲視窗的位置".into());
        }
        if rc.right <= 0 || rc.bottom <= 0 {
            return Err("遊戲視窗已最小化".into());
        }
        Ok(ClientArea { left: pt.x, top: pt.y, width: rc.right, height: rc.bottom })
    }
}

impl ClientArea {
    pub fn ratio_to_screen(&self, x: f64, y: f64) -> (i32, i32) {
        (
            self.left + (x * self.width as f64).round() as i32,
            self.top + (y * self.height as f64).round() as i32,
        )
    }
}

fn process_id(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

/// 視窗所屬程式的執行檔名稱
fn process_name(hwnd: HWND) -> Result<String, String> {
    unsafe {
        let pid = process_id(hwnd);
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return Err(format!("無法查詢前景程式 PID {pid}（錯誤碼 {}）", GetLastError()));
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return Err(format!("無法查詢前景程式 PID {pid} 的名稱"));
        }
        let full = OsString::from_wide(&buf[..len as usize]);
        std::path::Path::new(&full)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| "前景程式沒有檔名".into())
    }
}

/// 前景視窗是遊戲時回傳它；不是的話回傳原因
pub fn foreground_game() -> Result<Window, String> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return Err("目前沒有前景視窗".into());
    }
    let name = process_name(hwnd)?;
    if name.eq_ignore_ascii_case(GAME_EXE) {
        Ok(hwnd as Window)
    } else {
        Err(format!("前景視窗是 {name}，不是遊戲（{GAME_EXE}）"))
    }
}

/// 前景視窗是否屬於本程式
pub fn foreground_is_self() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        !hwnd.is_null() && process_id(hwnd) == GetCurrentProcessId()
    }
}

/// 滑鼠是否在 (x, y) 附近，而且底下的視窗與 w 屬於同一個程式
pub fn pointer_on(w: Window, x: i32, y: i32) -> Result<(), String> {
    let mut pt = POINT { x: 0, y: 0 };
    unsafe {
        if GetCursorPos(&mut pt) == 0 {
            return Err("讀不到滑鼠位置".into());
        }
        if (pt.x - x).abs() > 3 || (pt.y - y).abs() > 3 {
            return Err("滑鼠被移開了（執行中請不要動滑鼠）".into());
        }
    }
    if !point_belongs_to(w, pt) {
        return Err("點擊位置被其他視窗蓋住了".into());
    }
    Ok(())
}

/// 螢幕上這一點最上層的視窗是否屬於 w 的程式（會略過滑鼠可穿透的視窗）
pub fn point_belongs_to(w: Window, pt: POINT) -> bool {
    unsafe {
        let under = WindowFromPoint(pt);
        !under.is_null() && process_id(under) == process_id(w as HWND)
    }
}

// ---------------------------------------------------------------- 畫面擷取

/// 用 BitBlt 擷取螢幕上的一塊區域
pub fn capture(a: ClientArea) -> Result<Frame, String> {
    let (w, h) = (a.width as usize, a.height as usize);
    let mut bgra = vec![0u8; w * h * 4];
    unsafe {
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return Err("無法擷取畫面（GetDC）".into());
        }
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, a.width, a.height);
        let old = SelectObject(mem, bmp as _);
        let copied = BitBlt(mem, 0, 0, a.width, a.height, screen, a.left, a.top, SRCCOPY) != 0;
        SelectObject(mem, old);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: a.width,
            biHeight: -a.height, // 負值＝由上而下
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let lines = GetDIBits(mem, bmp, 0, h as u32, bgra.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        ReleaseDC(null_mut(), screen);
        if !copied || lines != a.height {
            return Err("無法擷取畫面（BitBlt）".into());
        }
    }
    Ok(Frame { width: w, height: h, bgra })
}

// ---------------------------------------------------------------- 模擬輸入

fn send(inputs: &[INPUT]) -> Result<(), String> {
    let n = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    if n as usize == inputs.len() {
        Ok(())
    } else {
        Err("系統擋下了模擬輸入（遊戲權限可能比本程式高）".into())
    }
}

fn key_input(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: INJECT_TAG },
        },
    }
}

/// 以掃描碼送出按鍵（DirectInput / Raw Input 遊戲也收得到）
pub fn send_key(vk: u16, down: bool) -> Result<(), String> {
    // MAPVK_VK_TO_VSC_EX = 4：延伸鍵會回傳 0xE0xx
    let sc = unsafe { MapVirtualKeyW(vk as u32, 4) };
    let mut flags = KEYEVENTF_SCANCODE;
    // End 等導覽鍵一定要用延伸碼，否則會變成數字鍵盤的 1
    if sc & 0xFF00 == 0xE000 || (0x21..=0x2E).contains(&vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    send(&[key_input(vk, (sc & 0xFF) as u16, flags)])
}

/// 送出一個 UTF-16 單位（按下＋放開）
pub fn send_unicode(unit: u16) -> Result<(), String> {
    send(&[key_input(0, unit, KEYEVENTF_UNICODE), key_input(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)])
}

fn mouse_input(dx: i32, dy: i32, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx, dy, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: INJECT_TAG },
        },
    }
}

/// 移動滑鼠到螢幕座標（同時用 SetCursorPos 與 SendInput，讓遊戲確實收到移動事件）
pub fn move_mouse(x: i32, y: i32) -> Result<(), String> {
    unsafe {
        SetCursorPos(x, y);
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2);
        let nx = ((x - vx) as f64 * 65535.0 / (vw - 1) as f64).round() as i32;
        let ny = ((y - vy) as f64 * 65535.0 / (vh - 1) as f64).round() as i32;
        send(&[mouse_input(nx, ny, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)])
    }
}

pub fn left_button(down: bool) -> Result<(), String> {
    send(&[mouse_input(0, 0, if down { MOUSEEVENTF_LEFTDOWN } else { MOUSEEVENTF_LEFTUP })])
}

// ---------------------------------------------------------------- 剪貼簿

const CF_UNICODETEXT: u32 = 13;
/// 內容不是一般記憶體區塊的格式（點陣圖、圖元檔、調色盤等）。圖片另有 CF_DIB 可還原
const HANDLE_FORMATS: [u32; 8] = [2, 3, 9, 14, 0x80, 0x82, 0x83, 0x8E];

struct OpenedClipboard;

impl OpenedClipboard {
    fn open() -> Result<Self, String> {
        for _ in 0..20 {
            if unsafe { OpenClipboard(null_mut()) } != 0 {
                return Ok(Self);
            }
            sleep_ms(15);
        }
        Err("剪貼簿被其他程式占用".into())
    }

    fn get(&self, format: u32) -> Option<Vec<u8>> {
        unsafe {
            let h = GetClipboardData(format);
            if h.is_null() {
                return None;
            }
            let size = GlobalSize(h as _);
            let p = GlobalLock(h as _);
            if p.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(p as *const u8, size).to_vec();
            GlobalUnlock(h as _);
            Some(bytes)
        }
    }

    fn set(&self, format: u32, bytes: &[u8]) -> Result<(), String> {
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
            let p = if h.is_null() { null_mut() } else { GlobalLock(h) };
            if p.is_null() {
                return Err("剪貼簿配置記憶體失敗".into());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
            GlobalUnlock(h);
            if SetClipboardData(format, h as _).is_null() {
                GlobalFree(h);
                return Err(format!("寫入剪貼簿失敗（錯誤碼 {}）", GetLastError()));
            }
        }
        Ok(())
    }

    fn text(&self) -> Option<String> {
        let units: Vec<u16> =
            self.get(CF_UNICODETEXT)?.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        Some(String::from_utf16_lossy(&units[..end]))
    }
}

impl Drop for OpenedClipboard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

pub fn clipboard_text() -> Result<String, String> {
    OpenedClipboard::open()?.text().ok_or_else(|| "剪貼簿裡沒有文字".into())
}

/// 寫入文字，並重新開啟剪貼簿讀回來確認
pub fn set_clipboard_text(text: &str) -> Result<(), String> {
    for _ in 0..3 {
        {
            let c = OpenedClipboard::open()?;
            unsafe { EmptyClipboard() };
            let bytes: Vec<u8> = wide(text).iter().flat_map(|u| u.to_le_bytes()).collect();
            c.set(CF_UNICODETEXT, &bytes)?;
        }
        if clipboard_text().is_ok_and(|t| t == text) {
            return Ok(());
        }
        sleep_ms(50);
    }
    Err("剪貼簿寫入後讀回的內容不一致，可能有其他程式在改剪貼簿".into())
}

/// 使用者原本的剪貼簿內容
pub struct ClipboardBackup {
    formats: Vec<(u32, Vec<u8>)>,
    /// 本程式最後一次寫入後的序號；不同就表示使用者又複製了別的東西
    last_seq: u32,
}

impl ClipboardBackup {
    pub fn take() -> Result<Self, String> {
        let c = OpenedClipboard::open()?;
        let mut formats = Vec::new();
        let mut f = 0;
        loop {
            f = unsafe { EnumClipboardFormats(f) };
            if f == 0 {
                break;
            }
            // 0x200–0x3FF 是私有／GDI 物件格式
            if !HANDLE_FORMATS.contains(&f) && !(0x200..=0x3FF).contains(&f) {
                if let Some(bytes) = c.get(f) {
                    formats.push((f, bytes));
                }
            }
        }
        Ok(Self { formats, last_seq: 0 })
    }

    pub fn put(&mut self, text: &str) -> Result<(), String> {
        let r = set_clipboard_text(text);
        self.last_seq = unsafe { GetClipboardSequenceNumber() };
        r
    }

    /// 還原。若使用者中途自己複製了新內容，就保留新的（回傳 false）
    pub fn restore(self) -> Result<bool, String> {
        let c = OpenedClipboard::open()?;
        if unsafe { GetClipboardSequenceNumber() } != self.last_seq {
            return Ok(false);
        }
        unsafe { EmptyClipboard() };
        for (f, bytes) in &self.formats {
            c.set(*f, bytes)?;
        }
        Ok(true)
    }
}

// ---------------------------------------------------------------- 權限 / 單一執行個體 / 訊息框

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// 以系統管理員身分重新啟動自己。成功送出要求回傳 true
pub fn relaunch_as_admin(arg: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let exe: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let (verb, arg) = (wide("runas"), wide(arg));
    let r = unsafe {
        ShellExecuteW(null_mut(), verb.as_ptr(), exe.as_ptr(), arg.as_ptr(), std::ptr::null(), SW_SHOWNORMAL)
    };
    r as isize > 32
}

/// 取得單一執行個體鎖（持有到程式結束）；已經有另一個在執行時回傳 false
pub fn acquire_single_instance() -> bool {
    let name = wide(r"Local\RedeemHelper_SingleInstance");
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        h.is_null() || GetLastError() != ERROR_ALREADY_EXISTS
    }
}

pub fn message_box(text: &str, title: &str, error: bool) {
    let (t, c) = (wide(text), wide(title));
    unsafe {
        MessageBoxW(null_mut(), t.as_ptr(), c.as_ptr(), MB_OK | if error { MB_ICONERROR } else { MB_ICONINFORMATION });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 在獨立的 window station 測剪貼簿，不會碰到使用者的剪貼簿。
    /// 會切換整個程式的 window station，所以要單獨執行：
    /// cargo test clipboard_backup -- --ignored
    #[test]
    #[ignore]
    fn clipboard_backup_roundtrip() {
        use windows_sys::Win32::System::StationsAndDesktops::{
            CreateWindowStationW, GetProcessWindowStation, GetUserObjectInformationW, SetProcessWindowStation, UOI_NAME,
        };
        unsafe {
            let ws = CreateWindowStationW(std::ptr::null(), 0, 0x37F, std::ptr::null());
            assert!(!ws.is_null(), "CreateWindowStation {}", GetLastError());
            assert!(SetProcessWindowStation(ws) != 0, "SetProcessWindowStation {}", GetLastError());
        }
        // 一定要確認已離開使用者的 WinSta0，才能動剪貼簿
        let mut name = [0u16; 64];
        let ok = unsafe {
            GetUserObjectInformationW(GetProcessWindowStation() as _, UOI_NAME, name.as_mut_ptr().cast(), 128, null_mut())
        };
        assert!(ok != 0 && !String::from_utf16_lossy(&name).starts_with("WinSta0"));
        // 同一登入階段會重複使用這個 window station，先清掉上次測試的內容
        {
            let _c = OpenedClipboard::open().unwrap();
            unsafe { EmptyClipboard() };
        }
        assert!(clipboard_text().is_err());
        set_clipboard_text("AAAA\nBBBB 原本").unwrap();
        {
            let c = OpenedClipboard::open().unwrap();
            c.set(0xC123, b"custom").unwrap();
        }
        let mut b = ClipboardBackup::take().unwrap();
        b.put("CODE1").unwrap();
        b.put("CODE2").unwrap();
        assert_eq!(clipboard_text().unwrap(), "CODE2");
        assert!(b.restore().unwrap());
        assert_eq!(clipboard_text().unwrap(), "AAAA\nBBBB 原本");
        assert_eq!(&OpenedClipboard::open().unwrap().get(0xC123).unwrap()[..6], b"custom");

        // 使用者中途複製了新內容 → 不覆蓋
        let mut b = ClipboardBackup::take().unwrap();
        b.put("CODE3").unwrap();
        set_clipboard_text("使用者新複製的").unwrap();
        assert!(!b.restore().unwrap());
        assert_eq!(clipboard_text().unwrap(), "使用者新複製的");
    }

    #[test]
    fn capture_and_identity() {
        // 只讀取螢幕左上角一小塊與前景程式，不送任何輸入。鎖定畫面或遠端桌面斷線時沒有畫面可讀
        if unsafe { GetForegroundWindow() }.is_null() {
            println!("略過：目前沒有可擷取的桌面");
            return;
        }
        let f = capture(ClientArea { left: 0, top: 0, width: 64, height: 32 }).unwrap();
        assert_eq!(f.bgra.len(), 64 * 32 * 4);
        assert!(!foreground_is_self());
    }

    #[test]
    fn ratio_maps_to_client_area() {
        let a = ClientArea { left: 100, top: 50, width: 2560, height: 1440 };
        let p = crate::config::Points::default();
        assert_eq!(a.ratio_to_screen(p.entry.x, p.entry.y), (100 + 1381, 50 + 439));
        assert_eq!(a.ratio_to_screen(p.blank.x, p.blank.y), (100 + 2176, 50 + 1126));
    }
}
