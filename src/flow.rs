//! 兌換流程的狀態機。所有輸入與擷取都透過 Backend，測試時換成假的遊戲畫面。
//!
//! 每個碼：畫面一點「>>」→ 等畫面二 → 點輸入框 → 貼上 → 點「确认」→ 等結果
//! → 點右下空白處回到畫面一 → 下一個。

use crate::codes::Status;
use crate::config::{Config, ConfirmMode, Point, TypeMode};
use crate::engine::{Level, Notice};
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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    User,
    Foreground(String),
    /// 開始時不在「設定 → 其他」：(原因, 量測值)
    NotHome(&'static str, String),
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
            Stop::NotHome(why, _) => (Level::Error, "沒有開始：遊戲不在「設定 → 其他」", format!("{why}。確認畫面沒錯卻仍無法開始，請用設定裡的「測試辨識」檢查。")),
            Stop::NoDialog(_) => (
                Level::Error,
                "已停止：兌換視窗沒有打開",
                "點了「兑换码」的 >> 但沒看到兌換視窗。請回到「設定 → 其他」再試一次；常發生的話，把進階設定的「左鍵按住」調大。".into(),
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

type R<T> = Result<T, Stop>;

pub struct Flow<'a, B: Backend, C: Recorder> {
    pub b: &'a mut B,
    pub rec: &'a mut C,
    pub cfg: &'a Config,
    /// 已送出的滑鼠／鍵盤按下次數，用來判斷「確認」到底送出去了沒
    presses: u64,
}

/// 依序兌換 codes，全部處理完回傳 Ok
pub fn run<B: Backend, C: Recorder>(b: &mut B, rec: &mut C, cfg: &Config, codes: &[String]) -> R<()> {
    let mut f = Flow { b, rec, cfg, presses: 0 };
    let (home, r) = f.wait_screen(Screen::Home, 800)?;
    if !home {
        let why = if r.is_black() {
            "擷取到的畫面是全黑的，請把遊戲改成無邊框視窗模式"
        } else if r.screen == Screen::Dialog {
            "目前是兌換視窗，請先點右下空白處關掉它"
        } else {
            "請先在遊戲打開「設定 → 其他」，清單捲到最上面，滑鼠移到空白處"
        };
        return Err(Stop::NotHome(why, r.describe()));
    }
    let mut last_fail: Option<&String> = None;
    for (i, code) in codes.iter().enumerate() {
        f.rec.begin(i, codes.len(), code);
        if i > 0 {
            f.wait(f.cfg.delays.interval_ms)?;
        }
        // 每次點「>>」前都重新確認；間隔中若跳出遲來的視窗，先關掉它
        let (home, r) = f.wait_screen(Screen::Home, 400)?;
        if !home {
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

impl<B: Backend, C: Recorder> Flow<'_, B, C> {
    /// 每次送輸入前、等待中的每一小段都會檢查：停止鍵、前景視窗
    fn check(&mut self) -> R<()> {
        if self.b.stop_requested() {
            return Err(Stop::User);
        }
        self.b.foreground().map_err(Stop::Foreground)
    }

    fn wait(&mut self, ms: u64) -> R<()> {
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
        let r = screen::read(&f, &self.cfg.detect);
        Ok((f, r))
    }

    /// 等到連續兩次取樣都是 want；逾時回傳 false 與最後一次量測
    fn wait_screen(&mut self, want: Screen, timeout: u64) -> R<(bool, Reading)> {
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

    fn click(&mut self, p: Point) -> R<()> {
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
        self.click(self.cfg.points.entry)?;
        let (ok, r) = self.wait_screen(Screen::Dialog, d.dialog_timeout_ms)?;
        if !ok {
            return Err(Stop::NoDialog(r.describe()));
        }
        self.wait(200)?; // 等開啟動畫結束
        self.click(self.cfg.points.input)?;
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
                || screen::typed_change(&before, &after) >= self.cfg.detect.typed_percent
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
            ConfirmMode::Click => self.click(self.cfg.points.confirm),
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
    fn go_home(&mut self) -> R<()> {
        let mut last = String::new();
        for _ in 0..self.cfg.delays.return_tries {
            self.click(self.cfg.points.blank)?;
            self.wait(150)?;
            let (ok, r) = self.wait_screen(Screen::Home, self.cfg.delays.return_ms)?;
            if ok {
                return Ok(());
            }
            last = r.describe();
        }
        Err(Stop::NoReturn(last))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::{Store, Which};
    use crate::screen::fake;

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Game {
        Home,
        Dialog,
        /// 獎勵視窗，要點幾次空白處才會關
        Reward(u32),
        /// 其他畫面，點什麼都沒反應
        Stuck,
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Outcome {
        Fail,
        AutoClose,
        Reward(u32),
        Stuck,
    }

    /// 假遊戲：依點擊位置改變畫面，並記錄所有收到的輸入
    struct FakeGame {
        cfg: Config,
        t: u64,
        state: Game,
        outcomes: Vec<(&'static str, Outcome)>,
        focused: bool,
        text: String,
        clipboard: String,
        cursor: Option<Point>,
        down: Vec<String>,
        submitted: Vec<String>,
        events: Vec<String>,
        shots: Vec<String>,
        stop_at: Option<u64>,
        /// 第 n 個輸入事件之後前景改變
        blur_after: Option<usize>,
        ignore_paste: bool,
        entry_dead: bool,
        clipboard_broken: bool,
        /// 確認後多久才反應
        latency: u64,
        pending: Option<(u64, Outcome)>,
    }

    impl FakeGame {
        fn new(outcomes: &[(&'static str, Outcome)]) -> Self {
            Self {
                cfg: Config::default(),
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

        fn clicked(&mut self) {
            let p = self.cursor.unwrap();
            let pts = self.cfg.points.clone();
            match self.state {
                Game::Home if p == pts.entry && !self.entry_dead => {
                    self.state = Game::Dialog;
                    self.focused = false;
                    self.text = "殘留".into();
                }
                Game::Dialog if p == pts.input => self.focused = true,
                Game::Dialog if p == pts.confirm => {
                    let code = std::mem::take(&mut self.text);
                    let o = self.outcomes.iter().find(|(c, _)| *c == code).map_or(Outcome::Fail, |x| x.1);
                    self.text = code.clone();
                    self.submitted.push(code);
                    self.pending = Some((self.t + self.latency, o));
                }
                Game::Dialog if p == pts.blank => self.state = Game::Home,
                Game::Reward(n) if p == pts.blank => {
                    self.state = if n <= 1 { Game::Home } else { Game::Reward(n - 1) }
                }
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
            Ok(match self.state {
                Game::Home => fake::home(),
                Game::Dialog => fake::dialog(self.text.chars().count()),
                Game::Reward(_) | Game::Stuck => Frame::solid(1000, 562, 90),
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

    struct Rec {
        store: Store,
        logs: Vec<String>,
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
    }

    struct Case {
        g: FakeGame,
        rec: Rec,
        path: std::path::PathBuf,
    }

    impl Case {
        fn new(name: &str, codes: &str, g: FakeGame) -> Self {
            let path = crate::codes::tests::temp_path(name);
            let (mut store, _) = Store::load(path.clone()).unwrap();
            store.add_text(codes).unwrap();
            Self { g, rec: Rec { store, logs: vec![] }, path }
        }

        fn run(&mut self, which: Which) -> R<()> {
            let codes = self.rec.store.codes(which);
            let cfg = self.g.cfg.clone();
            let r = run(&mut self.g, &mut self.rec, &cfg, &codes);
            assert!(self.g.down.is_empty(), "結束時還按著：{:?}", self.g.down);
            // 模擬關掉重開：狀態一律從檔案重新讀
            self.rec.store = Store::load(self.path.clone()).unwrap().0;
            r
        }

        fn statuses(&self) -> Vec<Status> {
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
            t += 137;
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
}
