//! 手動校準的提示視窗與滑鼠監聽。只在手動校準期間存在，結束立即移除。
//!
//! 提示是一個置頂的小視窗：不搶焦點、滑鼠會穿過去，放在遊戲畫面下方中間的空位，
//! 不會蓋到要辨識或點擊的位置。獨佔全螢幕時看不到，所以每一步也會有提示音。

use std::collections::VecDeque;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Mutex, Once};
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, InvalidateRect, HDC,
    SelectObject, SetBkMode, SetTextColor, DT_CALCRECT, DT_CENTER, DT_WORDBREAK, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    PostMessageW, PostThreadMessageW, RegisterClassW, SetLayeredWindowAttributes, SetWindowPos, SetWindowsHookExW,
    ShowWindow, TranslateMessage, UnhookWindowsHookEx, HC_ACTION, HTTRANSPARENT, HWND_TOPMOST, LWA_ALPHA, MSG,
    MSLLHOOKSTRUCT, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_SHOWNOACTIVATE, WH_MOUSE_LL, WM_APP, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_NCHITTEST, WM_PAINT, WM_QUIT, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::calibrate::Guard;
use crate::config::Point;
use crate::win::{self, ClientArea, Window};

/// 換了提示文字，請視窗重畫
const WM_REFRESH: u32 = WM_APP + 1;

struct State {
    game: Window,
    area: ClientArea,
    guard: Guard,
    clicks: VecDeque<Point>,
}

/// 滑鼠 hook 是全域函式，狀態只能放在這裡。None 表示沒有在校準
static STATE: Mutex<Option<State>> = Mutex::new(None);
static SWALLOW_UP: AtomicBool = AtomicBool::new(false);
static TEXT: Mutex<(u8, String)> = Mutex::new((0, String::new()));

/// 進行中的手動校準。丟棄時移除監聽與視窗
pub struct Session {
    thread: u32,
    /// 整數保存，方便跨執行緒
    window: usize,
    handle: Option<JoinHandle<()>>,
}

impl Session {
    pub fn start(game: Window) -> Result<Self, String> {
        let area = win::client_area(game)?;
        *STATE.lock().unwrap() = Some(State { game, area, guard: Guard::None, clicks: VecDeque::new() });
        SWALLOW_UP.store(false, Ordering::SeqCst);
        let (tx, rx) = channel();
        // 低階 hook 與視窗都需要訊息迴圈，放在同一條獨立執行緒
        let handle = std::thread::spawn(move || unsafe {
            let module = GetModuleHandleW(std::ptr::null());
            let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0);
            let window = if hook.is_null() { null_mut() } else { create_window(area) };
            let _ = tx.send((GetCurrentThreadId(), window as usize, !hook.is_null()));
            if hook.is_null() {
                return;
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            UnhookWindowsHookEx(hook);
            if !window.is_null() {
                DestroyWindow(window);
            }
        });
        match rx.recv() {
            Ok((thread, window, true)) => Ok(Self { thread, window, handle: Some(handle) }),
            _ => {
                *STATE.lock().unwrap() = None;
                Err("無法監聽滑鼠，不能手動校準".into())
            }
        }
    }

    pub fn show(&self, step: u8, text: &str, guard: Guard) {
        if let Some(s) = STATE.lock().unwrap().as_mut() {
            s.guard = guard;
            s.clicks.clear();
        }
        *TEXT.lock().unwrap() = (step, text.into());
        unsafe { PostMessageW(self.window as HWND, WM_REFRESH, 0, 0) };
    }

    pub fn click(&self) -> Option<Point> {
        STATE.lock().unwrap().as_mut()?.clicks.pop_front()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // 攔下的左鍵若還按著，等它放開再移除 hook，遊戲才不會收到單獨的放開事件
        for _ in 0..100 {
            if !SWALLOW_UP.load(Ordering::SeqCst) {
                break;
            }
            win::sleep_ms(10);
        }
        *STATE.lock().unwrap() = None;
        unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// 記錄在遊戲畫面上的左鍵，回傳是否攔截
fn on_press(pt: POINT) -> bool {
    let mut guard = STATE.lock().unwrap();
    let Some(s) = guard.as_mut() else { return false };
    let p = Point {
        x: (pt.x - s.area.left) as f64 / s.area.width as f64,
        y: (pt.y - s.area.top) as f64 / s.area.height as f64,
    };
    if !(0.0..1.0).contains(&p.x) || !(0.0..1.0).contains(&p.y) || !win::point_belongs_to(s.game, pt) {
        return false; // 點到其他視窗
    }
    s.clicks.push_back(p);
    match s.guard {
        Guard::None => false,
        Guard::All => true,
        Guard::Area(r) => (r.0..r.2).contains(&p.x) && (r.1..r.3).contains(&p.y),
    }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let ms = &*(lparam as *const MSLLHOOKSTRUCT);
        if ms.dwExtraInfo != win::INJECT_TAG {
            match wparam as u32 {
                WM_LBUTTONDOWN if on_press(ms.pt) => {
                    SWALLOW_UP.store(true, Ordering::SeqCst);
                    return 1;
                }
                WM_LBUTTONUP if SWALLOW_UP.swap(false, Ordering::SeqCst) => return 1,
                _ => {}
            }
        }
    }
    CallNextHookEx(null_mut(), code, wparam, lparam)
}

// ---------------------------------------------------------------- 提示視窗

/// 遊戲畫面下方中間。兩側的底部按鈕、清單與右下空白處都不會被蓋住
fn placement(a: ClientArea) -> (i32, i32, i32, i32) {
    let unit = (a.width as f64 / 2000.0).min(a.height as f64 / 1125.0);
    let (w, h) = ((820.0 * unit) as i32, (104.0 * unit) as i32);
    (a.left + (a.width as f64 * 0.565) as i32 - w / 2, a.top + a.height - h - (8.0 * unit) as i32, w, h)
}

unsafe fn create_window(a: ClientArea) -> HWND {
    static CLASS: Once = Once::new();
    let name = win::wide("RedeemHelperGuide");
    let module = GetModuleHandleW(std::ptr::null());
    CLASS.call_once(|| {
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(window_proc);
        wc.hInstance = module;
        wc.lpszClassName = name.as_ptr();
        RegisterClassW(&wc);
    });
    let (x, y, w, h) = placement(a);
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        name.as_ptr(), name.as_ptr(), WS_POPUP, x, y, w, h, null_mut(), null_mut(), module, std::ptr::null(),
    );
    if !hwnd.is_null() {
        SetLayeredWindowAttributes(hwnd, 0, 240, LWA_ALPHA);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
    hwnd
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_REFRESH => {
            // 有些遊戲會搶回最上層，每次換提示都重新置頂
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_PAINT => {
            paint(hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn paint(hwnd: HWND) {
    let (step, text) = TEXT.lock().unwrap().clone();
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    draw_tip(dc, rc, step, &text);
    EndPaint(hwnd, &ps);
}

unsafe fn draw_tip(dc: HDC, rc: RECT, step: u8, text: &str) {
    // COLORREF 是 0x00BBGGRR；配色和主視窗相同
    const BG: u32 = 0x211B11;
    const GOLD: u32 = 0x5CBBE0;
    const TEXT_COLOR: u32 = 0xEFEFE6;
    const MUTED: u32 = 0xA4A08A;
    let (bg, gold) = (CreateSolidBrush(BG), CreateSolidBrush(GOLD));
    FillRect(dc, &rc, bg);
    let k = rc.bottom as f64 / 104.0;
    let px = |v: f64| (v * k).round() as i32;
    FillRect(dc, &RECT { right: px(5.0), ..rc }, gold);
    SetBkMode(dc, TRANSPARENT as i32);

    let face = win::wide("Microsoft JhengHei UI");
    let font = |size: f64, weight: i32| {
        CreateFontW(-px(size).max(12), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr())
    };
    // text 放在 (y0, y1) 之間，垂直置中
    let draw = |s: &str, size: f64, weight: i32, color: u32, x0: i32, x1: i32, y0: i32, y1: i32| {
        let f = font(size, weight);
        let old = SelectObject(dc, f as _);
        SetTextColor(dc, color);
        let s = win::wide(s);
        let mut r = RECT { left: x0, top: 0, right: x1, bottom: 0 };
        let h = DrawTextW(dc, s.as_ptr(), -1, &mut r, DT_CENTER | DT_WORDBREAK | DT_CALCRECT);
        let top = y0 + ((y1 - y0 - h) / 2).max(0);
        let mut r = RECT { left: x0, top, right: x1, bottom: y1 };
        DrawTextW(dc, s.as_ptr(), -1, &mut r, DT_CENTER | DT_WORDBREAK);
        SelectObject(dc, old);
        DeleteObject(f as _);
    };
    if step > 0 {
        draw(&format!("{step} / 4"), 26.0, 700, GOLD, px(12.0), px(112.0), 0, rc.bottom);
        let size = if text.chars().count() > 34 { 18.0 } else { 23.0 };
        draw(text, size, 700, TEXT_COLOR, px(116.0), rc.right - px(14.0), px(6.0), px(74.0));
        draw("按 Esc 取消", 15.0, 400, MUTED, px(116.0), rc.right - px(14.0), px(76.0), px(100.0));
    }
    DeleteObject(bg as _);
    DeleteObject(gold as _);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 提示視窗不能蓋到底部按鈕、清單、右下空白處
    #[test]
    fn placement_avoids_buttons_and_blank_area() {
        use crate::{fake::arrange, layout::Layout};
        for (w, h) in [(1920, 1080), (1920, 1200), (2560, 1440), (3440, 1440)] {
            let (x, y, pw, _) = placement(ClientArea { left: 0, top: 0, width: w, height: h });
            let l: Layout = arrange((w as usize, h as usize), 1.0);
            let unit = l.home.pixel_scale(w as usize);
            assert!(x as f64 > 665.0 * unit && ((x + pw) as f64) < w as f64 - 400.0 * unit, "{w}x{h}");
            for p in l.blank_candidates() {
                assert!(p.y * (h as f64) < y as f64, "{w}x{h}");
            }
        }
    }

    /// 真的開一次提示視窗：不搶焦點、滑鼠會穿過去、結束後移除。
    /// 會在螢幕上短暫出現，所以要手動執行：cargo test guide_window -- --ignored
    #[test]
    #[ignore]
    fn guide_window() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindow, WindowFromPoint};
        let area = ClientArea { left: 0, top: 0, width: 1920, height: 1080 };
        let (x, y, w, h) = placement(area);
        *TEXT.lock().unwrap() = (1, "測試".into());
        unsafe {
            let hwnd = create_window(area);
            assert!(!hwnd.is_null());
            window_proc(hwnd, WM_REFRESH, 0, 0);
            win::sleep_ms(200);
            assert_ne!(GetForegroundWindow(), hwnd, "搶了焦點");
            assert_ne!(WindowFromPoint(POINT { x: x + w / 2, y: y + h / 2 }), hwnd, "滑鼠沒有穿過去");
            DestroyWindow(hwnd);
            assert_eq!(IsWindow(hwnd), 0);
        }
    }

    /// 把提示畫到記憶體存成 PNG：設定 REDEEM_GUIDE_SHOT 為輸出資料夾
    #[test]
    #[ignore]
    fn guide_picture() {
        use windows_sys::Win32::Graphics::Gdi::*;
        let dir = std::env::var("REDEEM_GUIDE_SHOT").expect("REDEEM_GUIDE_SHOT");
        let texts = [
            (1u8, "用左鍵點「兌換碼（兑换码）」那一列右邊的 >>"),
            (1, "剛才可能打開了別的頁面，請先手動關掉。回到「設定 → 其他」後，用左鍵點「兌換碼（兑换码）」那一列右邊的 >>"),
            (3, "用左鍵點「確認（确认）」。這一下會被攔住，不會送出"),
        ];
        for (i, &(width, height)) in [(1280, 720), (2560, 1440)].iter().enumerate() {
            let (_, _, w, h) = placement(ClientArea { left: 0, top: 0, width, height });
            for (j, (step, text)) in texts.iter().enumerate() {
                unsafe {
                    let dc = CreateCompatibleDC(null_mut());
                    let mut info: BITMAPINFO = std::mem::zeroed();
                    info.bmiHeader = BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB,
                        ..std::mem::zeroed()
                    };
                    let mut bits = null_mut();
                    let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
                    let old = SelectObject(dc, bmp as _);
                    draw_tip(dc, RECT { left: 0, top: 0, right: w, bottom: h }, *step, text);
                    GdiFlush();
                    let bgra = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
                    let (pw, ph, rgb) = crate::screen::Frame { width: w as usize, height: h as usize, bgra }.shrink_rgb(9999);
                    let path = std::path::Path::new(&dir).join(format!("guide{i}{j}.png"));
                    image::save_buffer(path, &rgb, pw, ph, image::ExtendedColorType::Rgb8).unwrap();
                    SelectObject(dc, old);
                    DeleteObject(bmp as _);
                    DeleteDC(dc);
                }
            }
        }
    }
}
