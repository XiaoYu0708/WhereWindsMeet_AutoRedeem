//! 背景引擎：全域快捷鍵、兌換執行緒、設定與進度、事件紀錄。GUI 只透過這裡的公開函式讀寫狀態。

use std::collections::VecDeque;
use std::io::Write;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock, RwLock};
use std::time::Instant;

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage, HC_ACTION, KBDLLHOOKSTRUCT,
    MB_ICONASTERISK, MB_ICONHAND, MB_OK, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_SYSKEYDOWN,
};

use crate::calibrate::{self, Guard, Guide};
use crate::codes::{self, Added, Item, Status, Store, Which};
use crate::config::{self, Config, Point};
use crate::flow::{self, Backend, Recorder, Stop};
use crate::guide;
use crate::hotkey::{self, Hotkey};
use crate::layout::{Layout, Rows, View};
use crate::locate;
use crate::screen::{self, Frame};
use crate::win::{self, Window};

/// 按下開始後，等使用者切回遊戲的時間
const WAIT_GAME_MS: u64 = 20_000;

struct Shared {
    cfg: Config,
    start: Hotkey,
    stop: Hotkey,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    /// 等使用者切回遊戲，切回後要做什麼
    Waiting(Job),
    /// 定位或校準中：目前在做什麼
    Locating(String),
    Running { index: usize, total: usize, code: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Redeem,
    Calibrate,
    Test,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Error,
}

/// 顯示在視窗裡的訊息：發生什麼事、接下來怎麼做
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub level: Level,
    pub title: String,
    pub detail: String,
}

static SHARED: RwLock<Option<Shared>> = RwLock::new(None);
static STORE: Mutex<Option<Store>> = Mutex::new(None);
static PHASE: Mutex<Phase> = Mutex::new(Phase::Idle);
static NOTICE: Mutex<Option<Notice>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);
/// 校準中：Esc 也可以取消
static CALIBRATING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static CAPTURING: AtomicBool = AtomicBool::new(false);
static CAPTURED: Mutex<Option<Option<String>>> = Mutex::new(None);
static TX: OnceLock<Sender<()>> = OnceLock::new();
static LOG: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
static REPAINT: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

// ---------------------------------------------------------------- 紀錄 / 通知

/// 寫入紀錄（畫面 + exe 旁的 RedeemHelper.log）。不可在 Hook 回呼中呼叫。
pub fn log(msg: impl Into<String>) {
    let t = win::local_time();
    let line = format!("[{:02}:{:02}:{:02}] {}", t.wHour, t.wMinute, t.wSecond, msg.into());
    let path = config::data_dir().join("RedeemHelper.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{:04}-{:02}-{:02} {line}", t.wYear, t.wMonth, t.wDay);
    }
    let mut l = LOG.lock().unwrap();
    l.push_back(line);
    while l.len() > 200 {
        l.pop_front();
    }
    drop(l);
    repaint();
}

pub fn logs() -> Vec<String> {
    LOG.lock().unwrap().iter().cloned().collect()
}

fn repaint() {
    if let Some(f) = REPAINT.get() {
        f();
    }
}

pub fn set_repaint(f: impl Fn() + Send + Sync + 'static) {
    let _ = REPAINT.set(Box::new(f));
}

fn beep(kind: u32) {
    unsafe { MessageBeep(kind) };
}

// ---------------------------------------------------------------- 設定與清單

pub fn init(cfg: Config, store: Store) -> Result<(), String> {
    *STORE.lock().unwrap() = Some(store);
    apply(cfg)
}

fn apply(cfg: Config) -> Result<(), String> {
    let cfg = cfg.validated()?;
    let start = hotkey::parse_hotkey(&cfg.hotkeys.start)?;
    let stop = hotkey::parse_hotkey(&cfg.hotkeys.stop)?;
    *SHARED.write().unwrap() = Some(Shared { cfg, start, stop });
    Ok(())
}

pub fn update_config(cfg: Config) -> Result<(), String> {
    let cfg = cfg.validated()?;
    config::save(&config::config_path(), &cfg)?;
    apply(cfg)
}

pub fn current_config() -> Config {
    SHARED.read().unwrap().as_ref().map(|s| s.cfg.clone()).unwrap_or_default()
}

struct StoreGuard(MutexGuard<'static, Option<Store>>);

impl std::ops::Deref for StoreGuard {
    type Target = Store;
    fn deref(&self) -> &Store {
        self.0.as_ref().expect("尚未 init")
    }
}

impl std::ops::DerefMut for StoreGuard {
    fn deref_mut(&mut self) -> &mut Store {
        self.0.as_mut().expect("尚未 init")
    }
}

fn store() -> StoreGuard {
    StoreGuard(STORE.lock().unwrap())
}

pub fn items() -> Vec<Item> {
    store().items().to_vec()
}

pub fn add_text(text: &str) -> Result<Added, String> {
    store().add_text(text)
}

pub fn retain(keep: impl FnMut(&Item) -> bool) -> Result<(), String> {
    store().retain(keep)
}

pub fn codes(which: Which) -> Vec<String> {
    store().codes(which)
}

/// 匯出已處理的碼成 JSON 檔，回傳 (路徑, 筆數)
pub fn export(only_ok: bool) -> Result<(String, usize), String> {
    let (json, n) = store().export_json(only_ok);
    if n == 0 {
        return Err("沒有可以匯出的兌換碼".into());
    }
    let t = win::local_time();
    let kind = if only_ok { "-ok" } else { "" };
    let name = format!("redeemed-codes{kind}-{:04}-{:02}-{:02}.json", t.wYear, t.wMonth, t.wDay);
    let path = config::data_dir().join(name);
    codes::write_atomic(&path, json.as_bytes()).map_err(|e| format!("無法寫入 {}：{e}", path.display()))?;
    Ok((path.display().to_string(), n))
}

// ---------------------------------------------------------------- 執行狀態

pub fn phase() -> Phase {
    PHASE.lock().unwrap().clone()
}

fn set_phase(p: Phase) {
    *PHASE.lock().unwrap() = p;
    repaint();
}

pub fn notice() -> Option<Notice> {
    NOTICE.lock().unwrap().clone()
}

pub fn set_notice(n: Notice) {
    *NOTICE.lock().unwrap() = Some(n);
    repaint();
}

pub fn clear_notice() {
    *NOTICE.lock().unwrap() = None;
}

pub fn busy() -> bool {
    BUSY.load(Ordering::SeqCst)
}

pub fn request_stop() {
    STOP.store(true, Ordering::SeqCst);
}

/// 開始兌換。wait_game：等使用者切回遊戲（從視窗按鈕開始時）
pub fn start(which: Which, wait_game: bool) {
    let list = codes(which);
    if list.is_empty() {
        set_notice(Notice {
            level: Level::Warn,
            title: "沒有要處理的兌換碼".into(),
            detail: "請先從剪貼簿貼上新的兌換碼。".into(),
        });
        log("清單裡沒有要處理的兌換碼");
        beep(MB_ICONHAND);
        return;
    }
    spawn_job(Job::Redeem, wait_game, move |window| run_job(window, list));
}

/// 擷取一次遊戲畫面並顯示辨識結果，不送出任何輸入
pub fn test_recognition() {
    spawn_job(Job::Test, true, |window| {
        let area = win::client_area(window).map_err(Stop::Error)?;
        let frame = win::capture(area).map_err(Stop::Error)?;
        let cfg = current_config();
        let found = locate::identify(&frame, &cfg.detect);
        let size = format!("遊戲畫面 {}x{}", area.width, area.height);
        Ok(match found {
            Some((s, l)) => Notice {
                level: Level::Ok,
                title: format!("辨識結果：{}", s.label()),
                detail: match s {
                    screen::Screen::Dialog => size,
                    _ => l.describe(frame.size()),
                },
            },
            None => {
                let v = View::guess(frame.size());
                let r = Rows::ALL.map(|rows| {
                    format!("{}：{}", rows.label(), screen::read(&frame, &cfg.detect, &Layout::new(rows, v, v)).describe())
                });
                Notice { level: Level::Warn, title: "辨識結果：認不出來".into(), detail: format!("{size}。{}", r.join("；")) }
            }
        })
    });
}

/// 校準位置。by_hand：跳過自動，直接請使用者點選
pub fn calibrate(by_hand: bool) {
    spawn_job(Job::Calibrate, true, move |window| {
        let cfg = current_config();
        log(format!("開始校準，停止鍵 {} 或 Esc", cfg.hotkeys.stop));
        beep(MB_ICONASTERISK);
        let t = win::local_time();
        let time = format!("{:02}-{:02} {:02}:{:02}", t.wMonth, t.wDay, t.wHour, t.wMinute);
        let mut backend = WinBackend::new(window);
        CALIBRATING.store(true, Ordering::SeqCst);
        let result = calibrate::run(&mut backend, &mut LiveRecorder, &cfg, by_hand, &time);
        CALIBRATING.store(false, Ordering::SeqCst);
        backend.finish();
        let new = result?;
        let c = new.calibration.clone().unwrap();
        // 全部成功才寫入設定檔
        update_config(new).map_err(|e| Stop::Calibration(Level::Error, e))?;
        Ok(Notice {
            level: Level::Ok,
            title: "校準完成，位置正確".into(),
            detail: format!(
                "{}，遊戲畫面 {}x{}，{}。沒有送出任何兌換碼，可以直接按開始。",
                if c.manual { "手動校準" } else { "自動校準" }, c.width, c.height, c.rows.label()
            ),
        })
    });
}

fn spawn_job(kind: Job, wait_game: bool, job: impl FnOnce(Window) -> Result<Notice, Stop> + Send + 'static) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    STOP.store(false, Ordering::SeqCst);
    clear_notice();
    set_phase(Phase::Waiting(kind));
    std::thread::spawn(move || {
        let result = wait_for_game(wait_game).and_then(job);
        let notice = result.unwrap_or_else(|e| {
            if let Some(r) = e.reading() {
                log(format!("量測值：{r}"));
            }
            e.notice()
        });
        log(format!("{}。{}", notice.title, notice.detail));
        let sound = if notice.level == Level::Ok { MB_OK } else { MB_ICONHAND };
        set_notice(notice);
        BUSY.store(false, Ordering::SeqCst);
        set_phase(Phase::Idle);
        beep(sound);
    });
}

fn wait_for_game(wait: bool) -> Result<Window, Stop> {
    let t0 = Instant::now();
    if wait {
        log("請在 20 秒內切回遊戲…");
    }
    let mut stable = 0;
    loop {
        if stop_pressed() {
            return Err(Stop::User);
        }
        match win::foreground_game() {
            Ok(w) => {
                stable += 1;
                // 剛切回遊戲時等畫面穩定
                if !wait || stable >= 10 {
                    return Ok(w);
                }
            }
            Err(e) if !wait || t0.elapsed().as_millis() as u64 > WAIT_GAME_MS => return Err(Stop::Foreground(e)),
            Err(_) => stable = 0,
        }
        win::sleep_ms(100);
    }
}

/// Hook 收到停止鍵，或直接輪詢到停止鍵被按住（Hook 失效時的備援）
fn stop_pressed() -> bool {
    let vk = SHARED.read().unwrap().as_ref().map(|s| s.stop.vk);
    STOP.load(Ordering::SeqCst) || vk.is_some_and(hotkey::is_down)
}

fn run_job(window: Window, list: Vec<String>) -> Result<Notice, Stop> {
    let cfg = current_config();
    // 等使用者放開修飾鍵，避免和送出的按鍵組合在一起
    for _ in 0..100 {
        if hotkey::current_modifiers() == (false, false, false, false) {
            break;
        }
        win::sleep_ms(20);
    }
    let area = win::client_area(window).map_err(Stop::Error)?;
    log(format!("開始兌換 {} 筆（遊戲畫面 {}x{}），停止鍵 {}", list.len(), area.width, area.height, cfg.hotkeys.stop));
    beep(MB_ICONASTERISK);

    let mut backend = WinBackend::new(window);
    let result = flow::run(&mut backend, &mut LiveRecorder, &cfg, &list);
    backend.finish();

    let items = items();
    let count = |s: Status| items.iter().filter(|i| i.status == s && list.contains(&i.code)).count();
    let tally = format!(
        "可能成功 {}、可能失敗 {}、結果不明 {}",
        count(Status::LikelyOk), count(Status::LikelyFail), count(Status::Unknown)
    );
    match result {
        Ok(()) => {
            let clean = count(Status::LikelyOk) == list.len();
            let next = if clean { "" } else { "，可能失敗的可以再跑一次" };
            Ok(Notice {
                level: Level::Ok,
                title: format!("全部處理完成，共 {} 筆", list.len()),
                detail: format!("{tally}。請對照截圖確認{next}。"),
            })
        }
        Err(e) => {
            log(format!("這次 {} 筆的狀態：{tally}、未處理 {}", list.len(), count(Status::Pending)));
            Err(e)
        }
    }
}

struct LiveRecorder;

impl Recorder for LiveRecorder {
    fn begin(&mut self, index: usize, total: usize, code: &str) {
        set_phase(Phase::Running { index, total, code: code.into() });
    }

    fn record(&mut self, code: &str, status: Status, note: &str, shot: &str) -> Result<(), String> {
        let t = win::local_time();
        store().update(code, |i| {
            i.status = status;
            i.note = note.into();
            i.time = if status == Status::Pending {
                String::new()
            } else {
                format!("{:02}-{:02} {:02}:{:02}", t.wMonth, t.wDay, t.wHour, t.wMinute)
            };
            i.shot = shot.into();
        })?;
        if matches!(status, Status::LikelyOk | Status::LikelyFail) {
            log(format!("{code}：{}，{note}", status.label()));
        }
        repaint();
        Ok(())
    }

    fn log(&mut self, msg: String) {
        log(msg);
    }

    fn status(&mut self, text: &str) {
        set_phase(Phase::Locating(text.into()));
    }
}

// ---------------------------------------------------------------- 真實後端

struct WinBackend {
    window: Window,
    t0: Instant,
    held_keys: Vec<u16>,
    left_down: bool,
    clipboard: Option<win::ClipboardBackup>,
    guide: Option<guide::Session>,
}

impl WinBackend {
    fn new(window: Window) -> Self {
        Self { window, t0: Instant::now(), held_keys: Vec::new(), left_down: false, clipboard: None, guide: None }
    }

    fn screen_pos(&self, p: Point) -> Result<(i32, i32), String> {
        Ok(win::client_area(self.window)?.ratio_to_screen(p.x, p.y))
    }

    /// 結束時一定會執行：放開還按著的鍵、還原剪貼簿
    fn finish(&mut self) {
        for vk in std::mem::take(&mut self.held_keys) {
            let _ = win::send_key(vk, false);
        }
        if std::mem::take(&mut self.left_down) {
            let _ = win::left_button(false);
        }
        if let Some(backup) = self.clipboard.take() {
            win::sleep_ms(300); // 剛按下 Ctrl+V 就停止時，讓遊戲先讀完
            match backup.restore() {
                Ok(true) => log("已還原原本的剪貼簿內容"),
                Ok(false) => log("剪貼簿在執行中有新的內容，保留新的不還原"),
                Err(e) => log(format!("剪貼簿還原失敗：{e}")),
            }
        }
    }
}

impl Backend for WinBackend {
    fn now_ms(&mut self) -> u64 {
        self.t0.elapsed().as_millis() as u64
    }

    fn sleep(&mut self, ms: u64) {
        win::sleep_ms(ms);
    }

    fn stop_requested(&mut self) -> bool {
        stop_pressed()
    }

    fn foreground(&mut self) -> Result<(), String> {
        if win::foreground_game()? == self.window {
            Ok(())
        } else {
            Err("遊戲開了另一個視窗".into())
        }
    }

    fn capture(&mut self) -> Result<Frame, String> {
        win::capture(win::client_area(self.window)?)
    }

    fn move_to(&mut self, p: Point) -> Result<(), String> {
        let (x, y) = self.screen_pos(p)?;
        win::move_mouse(x, y)
    }

    fn pointer_on(&mut self, p: Point) -> Result<(), String> {
        let (x, y) = self.screen_pos(p)?;
        win::pointer_on(self.window, x, y)
    }

    fn left_button(&mut self, down: bool) -> Result<(), String> {
        win::left_button(down)?;
        self.left_down = down;
        Ok(())
    }

    fn key(&mut self, vk: u16, down: bool) -> Result<(), String> {
        win::send_key(vk, down)?;
        self.held_keys.retain(|&k| k != vk);
        if down {
            self.held_keys.push(vk);
        }
        Ok(())
    }

    fn unicode(&mut self, unit: u16) -> Result<(), String> {
        win::send_unicode(unit)
    }

    fn clipboard_put(&mut self, text: &str) -> Result<(), String> {
        if self.clipboard.is_none() {
            self.clipboard = Some(win::ClipboardBackup::take()?);
        }
        self.clipboard.as_mut().unwrap().put(text)
    }

    fn save_shot(&mut self, frame: &Frame, code: &str) -> Result<String, String> {
        let dir = config::data_dir().join("screenshots");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let t = win::local_time();
        let safe: String = code.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).take(40).collect();
        let name = format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}_{safe}.png",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        );
        let (w, h, rgb) = frame.shrink_rgb(1280);
        image::save_buffer(dir.join(&name), &rgb, w, h, image::ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
        Ok(name)
    }
}

impl Guide for WinBackend {
    fn guide_start(&mut self) -> Result<(), String> {
        self.guide = Some(guide::Session::start(self.window)?);
        Ok(())
    }

    fn guide_show(&mut self, step: u8, text: &str, guard: Guard) {
        if let Some(g) = &self.guide {
            g.show(step, text, guard);
        }
        // 獨佔全螢幕看不到提示視窗時，靠主視窗、紀錄與提示音
        set_phase(Phase::Locating(format!("第 {step} / 4 步：{text}")));
        log(format!("校準第 {step} / 4 步：{text}"));
        beep(MB_ICONASTERISK);
    }

    fn guide_click(&mut self) -> Option<Point> {
        self.guide.as_ref()?.click()
    }

    fn guide_end(&mut self) {
        self.guide = None;
    }
}

// ---------------------------------------------------------------- 快捷鍵錄製

/// 直接輪詢鍵盤狀態。錄製時本程式視窗在前景，按鍵只會送到自己。
pub fn start_capture() {
    *CAPTURED.lock().unwrap() = None;
    if CAPTURING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let keys: Vec<u16> =
            (0x07u16..=0xFE).filter(|&vk| vk == hotkey::VK_ESCAPE || hotkey::key_name(vk).is_some()).collect();
        // 開始時已經按著的鍵不算，必須放開後再按下
        let mut was: Vec<bool> = keys.iter().map(|&vk| hotkey::is_down(vk)).collect();
        while CAPTURING.load(Ordering::SeqCst) {
            for (i, &vk) in keys.iter().enumerate() {
                let down = hotkey::is_down(vk);
                if down && !was[i] {
                    let combo = hotkey::format_combo(hotkey::current_modifiers(), vk);
                    *CAPTURED.lock().unwrap() = Some(combo); // Esc 沒有名稱 → None = 取消
                    // 等放開後才恢復快捷鍵，避免錄完的那一下就觸發
                    while hotkey::is_down(vk) {
                        win::sleep_ms(10);
                    }
                    CAPTURING.store(false, Ordering::SeqCst);
                    repaint();
                    return;
                }
                was[i] = down;
            }
            win::sleep_ms(10);
        }
    });
}

pub fn cancel_capture() {
    CAPTURING.store(false, Ordering::SeqCst);
    *CAPTURED.lock().unwrap() = None;
}

/// None = 還在等；Some(None) = 取消；Some(Some(s)) = 錄到 s
pub fn take_capture() -> Option<Option<String>> {
    CAPTURED.lock().unwrap().take()
}

// ---------------------------------------------------------------- 全域快捷鍵

/// 回傳 true 表示攔截（不傳給其他程式）
fn handle_key(vk: u16) -> bool {
    if CAPTURING.load(Ordering::SeqCst) {
        return false;
    }
    let guard = SHARED.read().unwrap();
    let Some(s) = guard.as_ref() else { return false };
    if BUSY.load(Ordering::SeqCst) {
        if vk == hotkey::VK_ESCAPE && CALIBRATING.load(Ordering::SeqCst) {
            STOP.store(true, Ordering::SeqCst);
            return true;
        }
        // 執行中只看停止鍵本身，不管修飾鍵：工具可能正按著 Ctrl 貼上
        if vk == s.stop.vk {
            STOP.store(true, Ordering::SeqCst);
            return true;
        }
        return vk == s.start.vk;
    }
    if vk == s.start.vk && hotkey::current_modifiers() == s.start.mods && win::foreground_game().is_ok() {
        if let Some(tx) = TX.get() {
            let _ = tx.send(());
        }
        return true;
    }
    false
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
        let down = wparam as u32 == WM_KEYDOWN || wparam as u32 == WM_SYSKEYDOWN;
        if down && kb.dwExtraInfo != win::INJECT_TAG && handle_key(kb.vkCode as u16) {
            return 1;
        }
    }
    CallNextHookEx(null_mut(), code, wparam, lparam)
}

pub fn start_hotkeys() -> Result<(), String> {
    let (tx, rx) = channel::<()>();
    TX.set(tx).map_err(|_| "快捷鍵已啟動".to_string())?;
    std::thread::spawn(move || rx.into_iter().for_each(|_| start(Which::Pending, false)));

    // Low-level hook 必須在有訊息迴圈的執行緒上安裝；獨立一條，避免畫面重繪造成輸入延遲
    let (ready_tx, ready_rx) = channel::<bool>();
    std::thread::spawn(move || unsafe {
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), GetModuleHandleW(std::ptr::null()), 0);
        let _ = ready_tx.send(!hook.is_null());
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
    if ready_rx.recv() == Ok(true) {
        Ok(())
    } else {
        Err("無法監聽快捷鍵，沒有緊急停止鍵就不能安全執行".into())
    }
}

// ---------------------------------------------------------------- 介面截圖用（不含在正式 exe）

#[cfg(feature = "preview")]
pub fn preview(phase: Phase, notice: Option<Notice>) {
    BUSY.store(phase != Phase::Idle, Ordering::SeqCst);
    *NOTICE.lock().unwrap() = notice;
    set_phase(phase);
}

/// 只改記憶體裡的設定，不寫檔
#[cfg(feature = "preview")]
pub fn preview_config(cfg: Config) {
    apply(cfg).unwrap();
}

#[cfg(feature = "preview")]
pub fn preview_status(code: &str, status: Status, note: &str) {
    LiveRecorder.record(code, status, note, "").unwrap();
}
