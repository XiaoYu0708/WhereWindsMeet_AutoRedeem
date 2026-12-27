//! 兌換流程的狀態機。所有輸入與擷取都透過 Backend，測試時換成假的遊戲畫面。
//!
//! 開始前先掃描畫面一（版型、縮放、位置），第一次打開兌換視窗時再掃描視窗，之後同一輪沿用。
//! 找不到就停止，不會用預設位置去點。
//!
//! 每個碼：畫面一點「>>」→ 等畫面二 → 點輸入框 → 貼上 → 點「确认」→ 等結果
//! → 點右下空白處回到畫面一 → 下一個。

use crate::codes::Status;
use crate::config::{Config, ConfirmMode, Point, TypeMode};
use crate::engine::{Level, Notice};
use crate::layout::{Layout, Rows, View};
use crate::locate::{self, Miss};
use crate::screen::{self, Frame, Reading, Screen};

const VK_BACK: u16 = 0x08;
const VK_RETURN: u16 = 0x0D;
const VK_LCONTROL: u16 = 0xA2;
const VK_SPACE: u16 = 0x20;
const VK_END: u16 = 0x23;
const VK_A: u16 = 0x41;
const VK_V: u16 = 0x56;

const SLICE_MS: u64 = 20;
const POLL_MS: u64 = 80;
/// 貼上後畫面遲遲沒變化時，最多再等多久
const TYPED_EXTRA_MS: u64 = 1500;

pub trait Backend {
    fn now_ms(&mut self) -> u64;
    fn sleep(&mut self, ms: u64);
    fn stop_requested(&mut self) -> bool;
    /// 前景還是不是開始時的那個遊戲視窗
    fn foreground(&mut self) -> Result<(), String>;
    fn capture(&mut self) -> Result<Frame, String>;
    fn move_to(&mut self, p: Point) -> Result<(), String>;
    /// 滑鼠真的在該位置上，而且底下是遊戲視窗
    fn pointer_on(&mut self, p: Point) -> Result<(), String>;
    fn left_button(&mut self, down: bool) -> Result<(), String>;
    fn key(&mut self, vk: u16, down: bool) -> Result<(), String>;
    /// 送出一個 UTF-16 單位（按下＋放開）
    fn unicode(&mut self, unit: u16) -> Result<(), String>;
    /// 寫入剪貼簿並讀回確認；第一次呼叫時要先保存使用者原本的內容
    fn clipboard_put(&mut self, text: &str) -> Result<(), String>;
    /// 存一張截圖，回傳檔名
    fn save_shot(&mut self, frame: &Frame, code: &str) -> Result<String, String>;
}

/// 流程回報的對象：進度存檔、介面、紀錄
pub trait Recorder {
    fn begin(&mut self, index: usize, total: usize, code: &str);
    fn record(&mut self, code: &str, status: Status, note: &str, shot: &str) -> Result<(), String>;
    fn log(&mut self, msg: String);
    /// 目前在做什麼（定位、校準時顯示）
    fn status(&mut self, text: &str);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    User,
    Foreground(String),
    /// 開始時不在「設定 → 其他」：(原因, 量測值)
    NotHome(String, String),
    /// 校準沒有完成：(程度, 原因)
    Calibration(Level, String),
    /// 點「>>」後沒有出現兌換視窗
    NoDialog(String),
    /// 輸入途中兌換視窗不見了
    DialogLost(String),
    /// 輸入後輸入框沒有變化
    NotTyped,
    /// 點空白處多次仍回不到「設定 → 其他」
    NoReturn(String),
    Pointer(String),
    Error(String),
}

impl Stop {
    /// 給使用者看的說明：發生什麼事、怎麼處理
    pub fn notice(&self) -> Notice {
        let (level, title, detail) = match self {
            Stop::User => (
                Level::Warn,
                "已停止",
                "進度已存檔，再按開始會從未處理的繼續。遊戲若還停在兌換視窗，請先點右下空白處關掉它。".into(),
            ),
            Stop::Foreground(e) => (Level::Error, "已停止：遊戲不在最前面", format!("{e}。請切回遊戲再開始，執行中不要切換視窗。")),
            Stop::NotHome(why, _) => (Level::Error, "沒有開始：找不到「兌換碼」的位置", format!("{why}。畫面沒錯卻一直這樣，請按「校準位置」。")),
            Stop::Calibration(level, e) => (*level, "校準沒有完成", format!("{e}。原本的位置設定沒有改變。")),
            Stop::NoDialog(_) => (
                Level::Error,
                "已停止：沒看到兌換視窗",
                "點了 >> 但沒看到兌換視窗，可能打開了別的頁面。請先在遊戲裡手動關掉它，回到「設定 → 其他」，再按「校準位置」。".into(),
            ),
            Stop::DialogLost(_) => (
                Level::Error,
                "已停止：兌換視窗中途關閉",
                "這個碼還沒按確認，仍是未處理。請回到「設定 → 其他」再開始。".into(),
            ),
            Stop::NotTyped => (
                Level::Error,
                "已停止：兌換碼沒有填進輸入框",
                "這個碼還沒按確認，仍是未處理。請把進階設定的「點輸入框後」調大，或把填入方式改成另一種。".into(),
            ),
            Stop::NoReturn(_) => (
                Level::Error,
                "已停止：回不到「設定 → 其他」",
                "點了多次空白處，畫面仍沒有回來。請在遊戲裡手動關掉目前的視窗，再按開始繼續。".into(),
            ),
            Stop::Pointer(e) => (Level::Error, "已停止：滑鼠位置不對", format!("{e}。請不要動滑鼠，並移開蓋住遊戲的視窗，再按開始繼續。")),
            Stop::Error(e) => (Level::Error, "已停止：發生錯誤", format!("{e}。進度已存檔，排除後可以再按開始繼續。")),
        };
        Notice { level, title: title.into(), detail }
    }

    /// 量測值（只寫進紀錄）
    pub fn reading(&self) -> Option<&str> {
        match self {
            Stop::NotHome(_, r) | Stop::NoDialog(r) | Stop::DialogLost(r) | Stop::NoReturn(r) => Some(r),
            _ => None,
        }
    }
}

pub type R<T> = Result<T, Stop>;

/// 開始時找畫面一，最多重試多久
pub const SCAN_HOME_MS: u64 = 1200;
/// 途中對不上時，重新掃描的時間
const RESCAN_MS: u64 = 500;
/// 兩次掃描的結果要幾乎相同才算數（畫面比例）
const AGREE: f64 = 0.003;

pub struct Flow<'a, B: Backend, C: Recorder> {
    pub b: &'a mut B,
    pub rec: &'a mut C,
    pub cfg: &'a Config,
    /// scan_home 成功後才有效；在那之前不會點任何東西
    pub layout: Layout,
    /// 兌換視窗的位置已經確定
    dialog_known: bool,
    /// 掃描時的畫面一，用來挑空白處
    pub home_frame: Option<Frame>,
    /// 已送出的滑鼠／鍵盤按下次數，用來判斷「確認」到底送出去了沒
    presses: u64,
}

/// 依序兌換 codes，全部處理完回傳 Ok
pub fn run<B: Backend, C: Recorder>(b: &mut B, rec: &mut C, cfg: &Config, codes: &[String]) -> R<()> {
    let mut f = Flow::new(b, rec, cfg);
    f.rec.status("正在定位「兌換碼」的按鈕，這一步只看畫面。");
    if let Err((miss, frame)) = f.scan_home(SCAN_HOME_MS)? {
        match f.saved(&frame, Screen::Home) {
            Some(l) => {
                f.rec.log(format!("自動定位沒有把握（{}），改用存下的校準：{}", miss.reason(), l.describe(frame.size())));
                f.layout = l;
                f.dialog_known = true;
            }
            None => return Err(not_home(&frame, cfg, miss)),
        }
    }
    let mut last_fail: Option<&String> = None;
    for (i, code) in codes.iter().enumerate() {
        f.rec.begin(i, codes.len(), code);
        if i > 0 {
            f.wait(f.cfg.delays.interval_ms)?;
        }
        // 每次點「>>」前都重新確認；對不上先重新定位，
        // 若是間隔中跳出遲來的視窗，就關掉它
        let (home, r) = f.wait_screen(Screen::Home, 400)?;
        if !home && f.scan_home(RESCAN_MS)?.is_err() {
            if !f.dialog_known {
                // 第一個碼：還沒確認過空白處，不點任何東西
                return Err(Stop::NotHome("畫面在定位後改變了，請回到「設定 → 其他」再開始".into(), r.describe()));
            }
            f.rec.log(format!("間隔中出現其他畫面，先回到「設定 → 其他」（{}）", r.describe()));
            if let Some(prev) = last_fail {
                f.record(prev, Status::Unknown, "之後才跳出其他畫面，請自行核對", "")?;
            }
            f.go_home()?;
        }
        let status = f.redeem(code)?;
        last_fail = (status == Status::LikelyFail).then_some(code);
    }
    Ok(())
}

/// 說明為什麼沒辦法開始
fn not_home(frame: &Frame, cfg: &Config, miss: Miss) -> Stop {
    let size = frame.size();
    let guess = |rows| Layout::new(rows, View::guess(size), View::guess(size));
    let readings = Rows::ALL.map(|rows| (rows, screen::read(frame, &cfg.detect, &guess(rows))));
    let mut why: String = if readings[0].1.is_black() {
        "擷取到的畫面是全黑的，請把遊戲改成無邊框視窗模式".into()
    } else if locate::identify(frame, &cfg.detect).is_some_and(|(s, _)| s == Screen::Dialog) {
        "目前是兌換視窗，請先點右下空白處關掉它".into()
    } else if miss == Miss::Ambiguous {
        "畫面上有好幾處都像「兌換碼」的按鈕，無法確定".into()
    } else {
        "請先在遊戲打開「設定 → 其他」，清單捲到最上面，滑鼠移到右邊空白處".into()
    };
    if let Some(c) = cfg.calibration.as_ref().filter(|c| !c.fits(size)) {
        why += &format!("（存下的校準是 {}x{}，和現在的 {}x{} 比例不同，不能用）", c.width, c.height, size.0, size.1);
    }
    let detail = readings.map(|(rows, r)| format!("{}：{}", rows.label(), r.describe())).join("；");
    Stop::NotHome(why, format!("遊戲畫面 {}x{}，{}。{detail}", size.0, size.1, miss.reason()))
}

/// 兩次找到的位置幾乎一樣
fn agree(a: &Layout, b: &Layout) -> bool {
    let near = |p: Point, q: Point| (p.x - q.x).abs() < AGREE && (p.y - q.y).abs() < AGREE;
    a.rows == b.rows && near(a.points.entry, b.points.entry) && near(a.points.input, b.points.input)
        && near(a.points.confirm, b.points.confirm)
}

impl<'a, B: Backend, C: Recorder> Flow<'a, B, C> {
    pub fn new(b: &'a mut B, rec: &'a mut C, cfg: &'a Config) -> Self {
        let layout = Layout::new(Rows::Three, View::IDENTITY, View::IDENTITY);
        Self { b, rec, cfg, layout, dialog_known: false, home_frame: None, presses: 0 }
    }

    pub fn grab(&mut self) -> R<Frame> {
        self.check()?;
        self.b.capture().map_err(Stop::Error)
    }

    /// 重複擷取，直到連續兩次找到同樣的位置
    fn scan(
        &mut self,
        timeout: u64,
        find: impl Fn(&Frame) -> Result<Layout, Miss>,
    ) -> R<Result<(Frame, Layout), (Miss, Frame)>> {
        let end = self.b.now_ms() + timeout;
        let mut last: Option<Layout> = None;
        loop {
            let frame = self.grab()?;
            let miss = match find(&frame) {
                Ok(l) if last.as_ref().is_some_and(|x| agree(x, &l)) => return Ok(Ok((frame, l))),
                Ok(l) => {
                    last = Some(l);
                    Miss::NotFound
                }
                Err(e) => {
                    last = None;
                    e
                }
            };
            // 剛找到第一次時，一定再看一次
            if self.b.now_ms() >= end && last.is_none() || self.b.now_ms() >= end + 1500 {
                return Ok(Err((miss, frame)));
            }
            self.wait(POLL_MS)?;
        }
    }

    /// 掃描畫面一：版型、縮放、「兌換碼」的位置。只看畫面，不點擊
    pub fn scan_home(&mut self, timeout: u64) -> R<Result<(), (Miss, Frame)>> {
        let detect = self.cfg.detect.clone();
        Ok(self.scan(timeout, |x| locate::find_home(x, &detect))?.map(|(frame, l)| {
            let p = l.points.entry;
            let (w, h) = frame.size();
            self.rec.log(format!(
                "定位設定畫面：{}，遊戲畫面 {w}x{h}，縮放 {:.3}，>> ({:.0},{:.0})",
                l.rows.label(), l.home.pixel_scale(w), p.x * w as f64, p.y * h as f64
            ));
            self.layout = l;
            self.dialog_known = false;
            self.home_frame = Some(frame);
        }))
    }

    /// 掃描兌換視窗：輸入框、「確認」與安全的空白處。只看畫面，不點擊
    pub fn scan_dialog(&mut self, timeout: u64) -> R<Result<Frame, (Miss, Frame)>> {
        let (detect, home) = (self.cfg.detect.clone(), self.layout.clone());
        let (frame, mut l) = match self.scan(timeout, |x| locate::find_dialog(x, &detect, &home))? {
            Ok(v) => v,
            Err(e) => return Ok(Err(e)),
        };
        let blank = self.home_frame.as_ref().and_then(|h| locate::pick_blank(h, &frame, &l));
        let Some(blank) = blank else {
            self.rec.log("找不到乾淨的空白處".into());
            return Ok(Err((Miss::NotFound, frame)));
        };
        l.points.blank = blank;
        self.rec.log(format!("定位完成：{}", l.describe(frame.size())));
        self.layout = l;
        self.dialog_known = true;
        Ok(Ok(frame))
    }

    /// 存下的校準：視窗比例相符，而且真的能認出目前的畫面才用
    fn saved(&self, frame: &Frame, want: Screen) -> Option<Layout> {
        let c = self.cfg.calibration.as_ref().filter(|c| c.fits(frame.size()))?;
        let l = Layout::from_calibration(c, &self.cfg.points);
        (screen::read(frame, &self.cfg.detect, &l).screen == want).then_some(l)
    }

    /// 點「>>」並確認兌換視窗的位置。找不到就停止，不再點任何東西
    fn open_dialog(&mut self) -> R<()> {
        self.click(self.layout.points.entry)?;
        let mut timeout = self.cfg.delays.dialog_timeout_ms;
        if self.dialog_known {
            if self.wait_screen(Screen::Dialog, timeout)?.0 {
                return Ok(());
            }
            timeout = RESCAN_MS;
        }
        // 全程用存下的校準時，沒有畫面一可以重新比對
        if self.home_frame.is_some() {
            let Err((miss, frame)) = self.scan_dialog(timeout)? else { return Ok(()) };
            if let Some(l) = self.saved(&frame, Screen::Dialog).filter(|l| l.rows == self.layout.rows) {
                self.rec.log(format!("視窗自動定位沒有把握（{}），改用存下的校準：{}", miss.reason(), l.describe(frame.size())));
                self.layout = l;
                self.dialog_known = true;
                return Ok(());
            }
        }
        let (_, r) = self.observe()?;
        Err(Stop::NoDialog(r.describe()))
    }

    /// 每次送輸入前、等待中的每一小段都會檢查：停止鍵、前景視窗
    pub fn check(&mut self) -> R<()> {
        if self.b.stop_requested() {
            return Err(Stop::User);
        }
        self.b.foreground().map_err(Stop::Foreground)
    }

    pub fn wait(&mut self, ms: u64) -> R<()> {
        let end = self.b.now_ms() + ms;
        loop {
            self.check()?;
            let now = self.b.now_ms();
            if now >= end {
                return Ok(());
            }
            self.b.sleep(SLICE_MS.min(end - now));
        }
    }

    fn observe(&mut self) -> R<(Frame, Reading)> {
        self.check()?;
        let f = self.b.capture().map_err(Stop::Error)?;
        let r = screen::read(&f, &self.cfg.detect, &self.layout);
        Ok((f, r))
    }

    /// 等到連續兩次取樣都是 want；逾時回傳 false 與最後一次量測
    pub fn wait_screen(&mut self, want: Screen, timeout: u64) -> R<(bool, Reading)> {
        let end = self.b.now_ms() + timeout;
        let mut hits = 0;
        loop {
            let (_, r) = self.observe()?;
            hits = if r.screen == want { hits + 1 } else { 0 };
            if hits >= 2 {
                return Ok((true, r));
            }
            if self.b.now_ms() >= end {
                return Ok((false, r));
            }
            self.wait(POLL_MS)?;
        }
    }

    pub fn click(&mut self, p: Point) -> R<()> {
        let mut result = Ok(());
        for _ in 0..3 {
            self.check()?;
            self.b.move_to(p).map_err(Stop::Error)?;
            self.wait(self.cfg.delays.move_ms)?;
            result = self.b.pointer_on(p);
            if result.is_ok() {
                break;
            }
        }
        result.map_err(Stop::Pointer)?;
        self.check()?;
        self.presses += 1;
        self.b.left_button(true).map_err(Stop::Error)?;
        let held = self.wait(self.cfg.delays.hold_ms);
        // 不論中途是否停止都要放開
        self.b.left_button(false).map_err(Stop::Error)?;
        held
    }

    fn tap(&mut self, vk: u16, hold_ms: u64) -> R<()> {
        self.check()?;
        self.presses += 1;
        self.b.key(vk, true).map_err(Stop::Error)?;
        let held = self.wait(hold_ms);
        self.b.key(vk, false).map_err(Stop::Error)?;
        held
    }

    fn ctrl_tap(&mut self, vk: u16) -> R<()> {
        self.check()?;
        self.b.key(VK_LCONTROL, true).map_err(Stop::Error)?;
        let r = self.wait(30).and_then(|_| self.tap(vk, 40)).and_then(|_| self.wait(30));
        self.b.key(VK_LCONTROL, false).map_err(Stop::Error)?;
        r
    }

    fn clear_input(&mut self) -> R<()> {
        self.ctrl_tap(VK_A)?;
        self.tap(VK_BACK, 20)?;
        if self.cfg.input.clear_backspaces > 0 {
            self.tap(VK_END, 20)?;
            for _ in 0..self.cfg.input.clear_backspaces {
                self.tap(VK_BACK, 1)?;
            }
        }
        self.wait(120)
    }

    fn enter_code(&mut self, code: &str) -> R<()> {
        match self.cfg.input.type_mode {
            TypeMode::Clipboard => {
                self.check()?;
                self.b.clipboard_put(code).map_err(Stop::Error)?;
                self.ctrl_tap(VK_V)
            }
            TypeMode::Unicode => {
                for unit in code.encode_utf16() {
                    self.check()?;
                    self.b.unicode(unit).map_err(Stop::Error)?;
                    self.wait(self.cfg.delays.char_ms)?;
                }
                Ok(())
            }
        }
    }

    fn record(&mut self, code: &str, status: Status, note: &str, shot: &str) -> R<()> {
        self.rec.record(code, status, note, shot).map_err(Stop::Error)
    }

    fn redeem(&mut self, code: &str) -> R<Status> {
        let d = &self.cfg.delays;
        self.open_dialog()?;
        self.wait(200)?; // 等開啟動畫結束
        self.click(self.layout.points.input)?;
        self.wait(d.focus_ms)?;
        self.clear_input()?;

        let (before, _) = self.observe()?;
        self.enter_code(code)?;
        self.wait(d.after_type_ms)?;
        // 看到文字出現＝遊戲已經讀完剪貼簿，之後才會再改剪貼簿
        let end = self.b.now_ms() + TYPED_EXTRA_MS;
        loop {
            let (after, r) = self.observe()?;
            if r.screen != Screen::Dialog {
                return Err(Stop::DialogLost(r.describe()));
            }
            if !self.cfg.input.check_typed
                || screen::typed_change(&before, &after, &self.layout) >= self.cfg.detect.typed_percent
            {
                break;
            }
            if self.b.now_ms() >= end {
                return Err(Stop::NotTyped);
            }
            self.wait(POLL_MS)?;
        }

        // 按確認前先寫檔：就算這時當掉，也知道這個碼可能已經送出
        self.record(code, Status::Unknown, "已按確認，還沒看到結果", "")?;
        let presses = self.presses;
        let sent = match self.cfg.input.confirm {
            ConfirmMode::Click => self.click(self.layout.points.confirm),
            ConfirmMode::Space => self.tap(VK_SPACE, d.hold_ms),
            ConfirmMode::Enter => self.tap(VK_RETURN, d.hold_ms),
        };
        if let Err(e) = sent {
            if self.presses == presses {
                self.record(code, Status::Pending, "", "")?;
            }
            return Err(e);
        }

        let (status, note, frame) = self.watch_result()?;
        let mut shot = String::new();
        if self.cfg.input.screenshots {
            match self.b.save_shot(&frame, code) {
                Ok(name) => shot = name,
                Err(e) => self.rec.log(format!("截圖沒存成：{e}")),
            }
        }
        self.record(code, status, note, &shot)?;
        self.go_home()?;
        Ok(status)
    }

    /// 觀察確認後的畫面。回傳 (狀態, 說明, 要存的截圖)
    fn watch_result(&mut self) -> R<(Status, &'static str, Frame)> {
        let d = &self.cfg.delays;
        let start = self.b.now_ms();
        let mut early: Option<Frame> = None; // 失敗提示可能很快淡出，所以先留一張
        let mut away = 0;
        loop {
            let (f, r) = self.observe()?;
            let elapsed = self.b.now_ms() - start;
            away = if r.screen == Screen::Dialog { 0 } else { away + 1 };
            if away >= 3 {
                self.wait(400)?; // 等動畫穩定
                let (f, r) = self.observe()?;
                match r.screen {
                    Screen::Home => return Ok((Status::LikelyOk, "視窗自動關閉，回到設定", f)),
                    Screen::Other => return Ok((Status::LikelyOk, "出現其他畫面（可能是獎勵視窗）", f)),
                    Screen::Dialog => away = 0,
                }
            } else if elapsed >= d.result_ms && away == 0 {
                return Ok((Status::LikelyFail, "確認後仍停在兌換視窗", early.unwrap_or(f)));
            } else if early.is_none() && elapsed >= d.shot_ms {
                early = Some(f);
            }
            self.wait(POLL_MS)?;
        }
    }

    /// 點空白處直到回到畫面一。至少點一次
    pub fn go_home(&mut self) -> R<()> {
        let mut last = String::new();
        for _ in 0..self.cfg.delays.return_tries {
            self.click(self.layout.points.blank)?;
            self.wait(150)?;
            let (ok, r) = self.wait_screen(Screen::Home, self.cfg.delays.return_ms)?;
            // 看起來是設定頁但位置對不上（例如視窗大小變了）：重新定位，不要一直點
            if ok || (r.blank >= self.cfg.detect.blank_bright_min && self.scan_home(RESCAN_MS)?.is_ok()) {
                return Ok(());
            }
            last = r.describe();
        }
        Err(Stop::NoReturn(last))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::codes::{Store, Which};
    use crate::fake;

    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum Game {
        Home,
        Dialog,
        /// 獎勵視窗，要點幾次空白處才會關
        Reward(u32),
        /// 其他畫面，點什麼都沒反應
        Stuck,
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum Outcome {
        Fail,
        AutoClose,
        Reward(u32),
        Stuck,
    }

    /// 假遊戲：依點擊位置改變畫面，並記錄所有收到的輸入
    pub struct FakeGame {
        pub cfg: Config,
        pub size: (usize, usize),
        /// 遊戲實際的排版
        pub truth: Layout,
        /// 點到不該點的東西
        pub stray: Vec<Point>,
        /// 模擬濾鏡：亮度 = 基底 + 倍率 × 原值
        pub haze: Option<(f64, f64)>,
        /// 用這張圖當畫面一／兌換視窗
        pub home_shot: Option<Frame>,
        pub dialog_shot: Option<Frame>,
        /// 送出第 n 個碼、回到設定後，遊戲視窗變成另一個大小
        pub resize_after: Option<(usize, (usize, usize))>,
        /// 第一次點 >> 沒有反應
        pub entry_dead_once: bool,
        pub user: crate::calibrate::tests::User,
        pub t: u64,
        pub state: Game,
        pub outcomes: Vec<(&'static str, Outcome)>,
        pub focused: bool,
        pub text: String,
        pub clipboard: String,
        pub cursor: Option<Point>,
        pub down: Vec<String>,
        pub submitted: Vec<String>,
        pub events: Vec<String>,
        pub shots: Vec<String>,
        pub stop_at: Option<u64>,
        /// 第 n 個輸入事件之後前景改變
        pub blur_after: Option<usize>,
        pub ignore_paste: bool,
        pub entry_dead: bool,
        pub clipboard_broken: bool,
        /// 確認後多久才反應
        pub latency: u64,
        pub pending: Option<(u64, Outcome)>,
    }

    impl FakeGame {
        pub fn new(outcomes: &[(&'static str, Outcome)]) -> Self {
            Self {
                cfg: Config::default(),
                size: fake::SMALL,
                truth: fake::plain(),
                stray: vec![],
                haze: None,
                home_shot: None,
                dialog_shot: None,
                resize_after: None,
                entry_dead_once: false,
                user: Default::default(),
                t: 0,
                state: Game::Home,
                outcomes: outcomes.to_vec(),
                focused: false,
                text: String::new(),
                clipboard: "原本的內容".into(),
                cursor: None,
                down: vec![],
                submitted: vec![],
                events: vec![],
                shots: vec![],
                stop_at: None,
                blur_after: None,
                ignore_paste: false,
                entry_dead: false,
                clipboard_broken: false,
                latency: 300,
                pending: None,
            }
        }

        fn event(&mut self, e: String) {
            assert!(self.foreground().is_ok(), "前景已改變卻仍送出：{e}");
            assert!(!self.stop_requested(), "已要求停止卻仍送出：{e}");
            self.events.push(e);
        }

        fn tick(&mut self) {
            if let Some((at, o)) = self.pending {
                if self.t >= at {
                    self.pending = None;
                    match o {
                        Outcome::Fail => {}
                        Outcome::AutoClose => self.state = Game::Home,
                        Outcome::Reward(n) => self.state = Game::Reward(n),
                        Outcome::Stuck => self.state = Game::Stuck,
                    }
                }
            }
        }

        pub fn clicked(&mut self) {
            let p = self.cursor.unwrap();
            let (hx, hy) = self.truth.home.invert(p);
            let (dx, dy) = self.truth.dialog.invert(p);
            let on_entry = (hx - 1079.5 - self.truth.rows.dx()).abs() < 21.0 && (hy - self.truth.rows.entry_y()).abs() < 21.0;
            let on_input = (678.0..1341.0).contains(&dx) && (547.0..597.0).contains(&dy);
            let on_confirm = (1002.0..1135.0).contains(&dx) && (723.0..752.0).contains(&dy);
            let on_band = (363.0..761.0).contains(&dy);
            match self.state {
                Game::Home if on_entry => {
                    if !self.entry_dead && !std::mem::take(&mut self.entry_dead_once) {
                        self.state = Game::Dialog;
                        self.focused = false;
                        self.text = "殘留".into();
                    }
                }
                // 點到其他設定項目、頂部列、底部按鈕
                Game::Home if hx < 1145.0 || hy < 108.0 || p.y > 1.0 - 100.0 / 1125.0 * self.truth.home.scale_y => {
                    self.stray.push(p)
                }
                Game::Dialog if on_input => self.focused = true,
                Game::Dialog if on_confirm => {
                    let code = std::mem::take(&mut self.text);
                    let o = self.outcomes.iter().find(|(c, _)| *c == code).map_or(Outcome::Fail, |x| x.1);
                    self.text = code.clone();
                    self.submitted.push(code);
                    self.pending = Some((self.t + self.latency, o));
                }
                Game::Dialog if !on_band => {
                    self.state = Game::Home;
                    if let Some((_, size)) = self.resize_after.filter(|r| r.0 == self.submitted.len()) {
                        self.size = size;
                        self.truth = fake::arrange_rows(self.truth.rows, size, 1.0);
                    }
                }
                Game::Reward(n) => self.state = if n <= 1 { Game::Home } else { Game::Reward(n - 1) },
                _ => {}
            }
        }
    }

    impl Backend for FakeGame {
        fn now_ms(&mut self) -> u64 {
            self.t
        }
        fn sleep(&mut self, ms: u64) {
            self.t += ms;
            self.tick();
        }
        fn stop_requested(&mut self) -> bool {
            self.stop_at.is_some_and(|t| self.t >= t)
        }
        fn foreground(&mut self) -> Result<(), String> {
            match self.blur_after {
                Some(n) if self.events.len() >= n => Err("前景視窗是 notepad.exe".into()),
                _ => Ok(()),
            }
        }
        fn capture(&mut self) -> Result<Frame, String> {
            let f = match self.state {
                Game::Home if self.home_shot.is_some() => self.home_shot.clone().unwrap(),
                Game::Dialog if self.dialog_shot.is_some() => self.dialog_shot.clone().unwrap(),
                Game::Home => fake::home_in(self.size, &self.truth),
                Game::Dialog => fake::dialog_in(self.size, &self.truth, self.text.chars().count()),
                Game::Reward(_) | Game::Stuck => Frame::solid(self.size.0, self.size.1, 90),
            };
            Ok(match self.haze {
                Some((base, k)) => f.map(|c| base + k * c),
                None => f,
            })
        }
        fn move_to(&mut self, p: Point) -> Result<(), String> {
            self.event("move".into());
            self.cursor = Some(p);
            Ok(())
        }
        fn pointer_on(&mut self, p: Point) -> Result<(), String> {
            (self.cursor == Some(p)).then_some(()).ok_or("滑鼠被移開".into())
        }
        fn left_button(&mut self, down: bool) -> Result<(), String> {
            if down {
                self.event("left".into());
                self.down.push("left".into());
            } else {
                self.down.retain(|k| k != "left");
                self.clicked();
            }
            Ok(())
        }
        fn key(&mut self, vk: u16, down: bool) -> Result<(), String> {
            let name = format!("vk{vk:02X}");
            if !down {
                self.down.retain(|k| *k != name);
                return Ok(());
            }
            self.event(name.clone());
            let ctrl = self.down.iter().any(|k| *k == format!("vk{VK_LCONTROL:02X}"));
            self.down.push(name);
            if self.focused && self.state == Game::Dialog {
                match vk {
                    // 這個假遊戲不支援 Ctrl+A，只能靠 Backspace 清空
                    VK_BACK => drop(self.text.pop()),
                    VK_V if ctrl && !self.ignore_paste => self.text.push_str(&self.clipboard.clone()),
                    _ => {}
                }
            }
            Ok(())
        }
        fn unicode(&mut self, unit: u16) -> Result<(), String> {
            self.event(format!("u{unit:04X}"));
            if self.focused {
                self.text.push(char::from_u32(unit as u32).unwrap());
            }
            Ok(())
        }
        fn clipboard_put(&mut self, text: &str) -> Result<(), String> {
            if self.clipboard_broken {
                return Err("剪貼簿被其他程式占用".into());
            }
            self.clipboard = text.into();
            Ok(())
        }
        fn save_shot(&mut self, _: &Frame, code: &str) -> Result<String, String> {
            self.shots.push(code.into());
            Ok(format!("{code}.png"))
        }
    }

    pub struct Rec {
        pub store: Store,
        pub logs: Vec<String>,
    }

    impl Recorder for Rec {
        fn begin(&mut self, _: usize, _: usize, _: &str) {}
        fn record(&mut self, code: &str, status: Status, note: &str, shot: &str) -> Result<(), String> {
            self.store.update(code, |i| {
                i.status = status;
                i.note = note.into();
                i.shot = shot.into();
            })
        }
        fn log(&mut self, msg: String) {
            self.logs.push(msg);
        }
        fn status(&mut self, _: &str) {}
    }

    pub struct Case {
        pub g: FakeGame,
        pub rec: Rec,
        path: std::path::PathBuf,
    }

    impl Case {
        pub fn new(name: &str, codes: &str, g: FakeGame) -> Self {
            let path = crate::codes::tests::temp_path(name);
            let (mut store, _) = Store::load(path.clone()).unwrap();
            store.add_text(codes).unwrap();
            Self { g, rec: Rec { store, logs: vec![] }, path }
        }

        pub fn run(&mut self, which: Which) -> R<()> {
            let codes = self.rec.store.codes(which);
            let cfg = self.g.cfg.clone();
            let r = run(&mut self.g, &mut self.rec, &cfg, &codes);
            assert!(self.g.down.is_empty(), "結束時還按著：{:?}", self.g.down);
            assert!(self.g.stray.is_empty(), "點到其他地方：{:?}", self.g.stray);
            // 模擬關掉重開：狀態一律從檔案重新讀
            self.rec.store = Store::load(self.path.clone()).unwrap().0;
            r
        }

        pub fn statuses(&self) -> Vec<Status> {
            self.rec.store.items().iter().map(|i| i.status).collect()
        }
    }

    impl Drop for Case {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.path.parent().unwrap());
        }
    }

    use Status::*;

    #[test]
    fn whole_list_with_every_outcome() {
        let g = FakeGame::new(&[("GOOD1", Outcome::AutoClose), ("GIFT1", Outcome::Reward(2)), ("BAD1", Outcome::Fail)]);
        let mut c = Case::new("all", "GOOD1 BAD1 GIFT1 BAD2", g);
        assert_eq!(c.run(Which::Pending), Ok(()));
        // 殘留文字有清掉，送出的正好是每個碼一次
        assert_eq!(c.g.submitted, ["GOOD1", "BAD1", "GIFT1", "BAD2"]);
        assert_eq!(c.statuses(), [LikelyOk, LikelyFail, LikelyOk, LikelyFail]);
        assert_eq!(c.g.state, Game::Home);
        assert_eq!(c.g.shots.len(), 4);
        // 預設用貼上，不逐字輸入，也不按空白鍵
        assert!(c.g.events.contains(&"vk56".into()));
        assert!(!c.g.events.iter().any(|e| e.starts_with('u') || e == "vk20"));
    }

    #[test]
    fn unicode_mode_and_confirm_by_enter_do_not_touch_clipboard() {
        let mut g = FakeGame::new(&[]);
        g.cfg.input.type_mode = TypeMode::Unicode;
        g.cfg.input.confirm = ConfirmMode::Enter;
        let mut c = Case::new("unicode", "CODE1", g);
        assert_eq!(c.run(Which::Pending), Ok(()));
        assert_eq!(c.g.clipboard, "原本的內容");
        assert!(c.g.events.contains(&"vk0D".into()) && c.g.events.contains(&"u0043".into()));
    }

    #[test]
    fn refuses_to_start_elsewhere() {
        for state in [Game::Dialog, Game::Stuck] {
            let mut g = FakeGame::new(&[]);
            g.state = state;
            let mut c = Case::new("nothome", "CODE1", g);
            assert!(matches!(c.run(Which::Pending), Err(Stop::NotHome(..))));
            assert!(c.g.events.is_empty(), "不該送出任何輸入");
            assert_eq!(c.statuses(), [Pending]);
        }
    }

    #[test]
    fn stops_when_dialog_never_opens() {
        let mut g = FakeGame::new(&[]);
        g.entry_dead = true;
        let mut c = Case::new("nodialog", "CODE1 CODE2", g);
        assert!(matches!(c.run(Which::Pending), Err(Stop::NoDialog(_))));
        assert_eq!(c.g.events.iter().filter(|e| *e == "left").count(), 1);
        assert_eq!(c.statuses(), [Pending, Pending]);
    }

    #[test]
    fn stops_when_it_cannot_return() {
        let g = FakeGame::new(&[("CODE1", Outcome::Stuck)]);
        let mut c = Case::new("noreturn", "CODE1 CODE2", g);
        assert!(matches!(c.run(Which::Pending), Err(Stop::NoReturn(_))));
        // >>、輸入框、確認，加上重試上限次數的空白處
        let clicks = c.g.events.iter().filter(|e| *e == "left").count();
        assert_eq!(clicks, 3 + c.g.cfg.delays.return_tries as usize);
        assert_eq!(c.statuses(), [LikelyOk, Pending]);
    }

    #[test]
    fn does_not_confirm_when_paste_had_no_effect() {
        let mut g = FakeGame::new(&[]);
        g.ignore_paste = true;
        let mut c = Case::new("nopaste", "CODE1", g);
        assert_eq!(c.run(Which::Pending), Err(Stop::NotTyped));
        assert!(c.g.submitted.is_empty());
        assert_eq!(c.statuses(), [Pending]);
    }

    #[test]
    fn does_not_paste_when_clipboard_write_fails() {
        let mut g = FakeGame::new(&[]);
        g.clipboard_broken = true;
        let mut c = Case::new("clipfail", "CODE1", g);
        assert!(matches!(c.run(Which::Pending), Err(Stop::Error(_))));
        assert!(!c.g.events.contains(&"vk56".into()));
        assert_eq!(c.statuses(), [Pending]);
    }

    /// 在每一個輸入事件之後切走視窗：都要立刻停止（FakeGame::event 會檢查沒有多送）
    #[test]
    fn foreground_change_at_any_point_stops() {
        let total = {
            let mut c = Case::new("blur", "CODE1 CODE2", FakeGame::new(&[]));
            c.run(Which::Pending).unwrap();
            c.g.events.len()
        };
        for n in 0..total {
            let mut g = FakeGame::new(&[]);
            g.blur_after = Some(n);
            let mut c = Case::new("blur", "CODE1 CODE2", g);
            assert!(matches!(c.run(Which::Pending), Err(Stop::Foreground(_))), "n={n}");
            assert_eq!(c.g.events.len(), n);
        }
    }

    /// 在任何時間點按停止，都要在一小段等待內停下、放開按鍵，而且續跑後每個碼都有處理到
    #[test]
    fn stop_at_any_time_then_resume() {
        let mut t = 0;
        loop {
            let mut g = FakeGame::new(&[("CODE1", Outcome::AutoClose)]);
            g.stop_at = Some(t);
            let mut c = Case::new("stop", "CODE1 CODE2", g);
            let r = c.run(Which::Pending);
            if r.is_ok() {
                break;
            }
            assert_eq!(r, Err(Stop::User));
            assert!(c.g.t <= t + SLICE_MS, "停止太慢：{} → {}", t, c.g.t);
            // 沒送出的一定還是未處理；標成其他狀態的一定送出過
            for i in c.rec.store.items() {
                let sent = c.g.submitted.contains(&i.code);
                assert_eq!(sent, i.status != Pending, "t={t} {i:?}");
            }
            // 使用者把視窗關回設定頁後繼續
            c.g.stop_at = None;
            c.g.state = Game::Home;
            c.g.pending = None;
            let before = c.g.submitted.clone();
            assert_eq!(c.run(Which::Pending), Ok(()));
            for code in ["CODE1", "CODE2"] {
                assert_eq!(c.g.submitted.iter().filter(|s| *s == code).count(), 1, "t={t} {before:?}");
            }
            t += 311;
        }
        assert!(t > 5000);
    }

    #[test]
    fn rerun_only_failed() {
        let g = FakeGame::new(&[("GOOD1", Outcome::AutoClose)]);
        let mut c = Case::new("rerun", "GOOD1 BAD1", g);
        c.run(Which::Pending).unwrap();
        c.rec.store.add_text("NEW1").unwrap();
        c.g.submitted.clear();
        c.g.outcomes.push(("BAD1", Outcome::AutoClose));
        c.run(Which::Failed).unwrap();
        assert_eq!(c.g.submitted, ["BAD1"]);
        assert_eq!(c.statuses(), [LikelyOk, LikelyOk, Pending]);
    }

    /// 伺服器很慢：先判斷為可能失敗，回到設定後才跳出獎勵 → 改標結果不明，並先關掉再繼續
    #[test]
    fn late_popup_marks_previous_as_unknown() {
        let mut g = FakeGame::new(&[("SLOW1", Outcome::Reward(1))]);
        g.latency = 4000;
        let mut c = Case::new("late", "SLOW1 CODE2", g);
        assert_eq!(c.run(Which::Pending), Ok(()));
        assert_eq!(c.g.submitted, ["SLOW1", "CODE2"]);
        assert_eq!(c.statuses(), [Unknown, LikelyFail]);
    }

    fn game(rows: Rows, size: (usize, usize), ui: f64) -> FakeGame {
        let mut g = FakeGame::new(&[("GOOD1", Outcome::AutoClose), ("GIFT1", Outcome::Reward(1))]);
        g.size = size;
        g.truth = fake::arrange_rows(rows, size, ui);
        g
    }

    /// 沒有任何校準資料，各種版型與比例都直接完整跑一輪。
    /// FakeGame 會檢查沒有點到其他設定項目（用戶中心、帳號綁定等）
    #[test]
    fn runs_without_calibration() {
        for rows in Rows::ALL {
            for (size, ui) in [((1000, 562), 1.0), ((1000, 625), 1.0), ((1290, 540), 1.0), ((960, 540), 0.85), ((960, 540), 1.15)] {
                let mut c = Case::new("nocal", "GOOD1 BAD1 GIFT1", game(rows, size, ui));
                assert_eq!(c.g.cfg.calibration, None);
                assert_eq!(c.run(Which::Pending), Ok(()), "{rows:?} {size:?} {ui}");
                assert_eq!(c.g.submitted, ["GOOD1", "BAD1", "GIFT1"]);
                assert_eq!(c.statuses(), [LikelyOk, LikelyFail, LikelyOk]);
                let log = c.rec.logs.join("\n");
                assert!(log.contains(rows.label()) && log.contains(&format!("{}x{}", size.0, size.1)) && log.contains("縮放"), "{log}");
            }
        }
    }

    /// 用三台電腦的真實畫面一（縮圖）跑一輪；對話框是合成的
    #[test]
    fn runs_on_real_home_screens() {
        for (name, rows) in [("home.png", Rows::Three), ("home-two-rows.png", Rows::Two), ("home-16x10.png", Rows::Three)] {
            let home = fake::fixture(name);
            let mut g = game(rows, home.size(), 1.0);
            g.home_shot = Some(home);
            let mut c = Case::new("real", "GOOD1 BAD1", g);
            assert_eq!(c.run(Which::Pending), Ok(()), "{name}");
            assert_eq!(c.g.submitted, ["GOOD1", "BAD1"]);
        }
    }

    /// 掃描沒把握就不送出任何點擊，而且會建議校準
    #[test]
    fn failed_scan_sends_nothing() {
        let shots = [
            fake::scrolled(&fake::fixture("home.png"), 70.0),
            fake::scrolled(&fake::fixture("home-two-rows.png"), 35.0),
            fake::fixture("home.png").map(|c| 90.0 + c * 0.35),
            Frame::solid(1000, 562, 215),
            Frame::solid(1000, 562, 0),
        ];
        for (i, shot) in shots.into_iter().enumerate() {
            let mut g = game(Rows::Three, shot.size(), 1.0);
            g.home_shot = Some(shot);
            let mut c = Case::new("scanfail", "CODE1", g);
            let Err(e) = c.run(Which::Pending) else { panic!("{i}") };
            assert!(matches!(e, Stop::NotHome(..)), "{i} {e:?}");
            assert!(e.notice().detail.contains("校準位置"));
            assert!(c.g.events.is_empty(), "{i}");
            assert_eq!(c.statuses(), [Pending]);
        }
    }

    /// 兌換視窗認不出來：只點過一次 >>，沒有貼上、沒有按確認
    #[test]
    fn unknown_dialog_stops_before_typing() {
        let mut g = game(Rows::Two, (1000, 625), 1.0);
        g.dialog_shot = Some(Frame::solid(1000, 625, 60));
        let mut c = Case::new("dialogfail", "CODE1 CODE2", g);
        let Err(e) = c.run(Which::Pending) else { panic!() };
        assert!(matches!(e, Stop::NoDialog(_)) && e.notice().detail.contains("手動關掉"));
        assert_eq!(c.g.events, ["move", "left"]);
        assert_eq!(c.g.clipboard, "原本的內容");
        assert_eq!(c.statuses(), [Pending, Pending]);
    }

    /// 途中畫面位置改變（例如調整視窗大小）→ 重新掃描後繼續
    #[test]
    fn rescans_when_layout_changes() {
        let mut g = game(Rows::Three, (1000, 562), 1.0);
        g.resize_after = Some((1, (1000, 625)));
        let mut c = Case::new("resize", "BAD1 BAD2 BAD3", g);
        assert_eq!(c.run(Which::Pending), Ok(()));
        assert_eq!(c.g.submitted, ["BAD1", "BAD2", "BAD3"]);
        assert!(c.rec.logs.iter().filter(|l| l.contains("定位完成")).count() >= 2);
    }

    /// 自動認不出來時，比例與版型相符的校準可以用；比例不同就不用
    #[test]
    fn saved_calibration_is_only_a_fallback() {
        for (size, ok) in [((1000, 625), true), ((1000, 562), false)] {
            let mut g = game(Rows::Two, size, 1.0);
            g.haze = Some((90.0, 0.35));
            let l = fake::arrange_rows(Rows::Two, (1000, 625), 1.0);
            g.cfg.calibration = Some(crate::layout::Calibration {
                width: 1920, height: 1200, time: String::new(), manual: true, rows: Rows::Two, home: l.home, dialog: l.dialog,
            });
            g.cfg.points = l.points.clone();
            let shot = |f: Frame| f.map(|c| 90.0 + 0.35 * c);
            g.cfg.detect = locate::thresholds(&shot(fake::home_in((1000, 625), &l)), &shot(fake::dialog_in((1000, 625), &l, 0)), &l, &g.cfg.detect).unwrap();
            let mut c = Case::new("saved", "BAD1", g);
            let r = c.run(Which::Pending);
            if ok {
                assert_eq!(r, Ok(()));
                assert!(c.rec.logs.iter().any(|l| l.contains("存下的校準")), "{:?}", c.rec.logs);
            } else {
                let Err(e) = r else { panic!() };
                assert!(e.notice().detail.contains("比例不同"));
                assert!(c.g.events.is_empty());
            }
        }
    }
}
