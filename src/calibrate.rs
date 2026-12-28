//! 位置校準。每次開始兌換本來就會自動定位，這裡用來事先測試整套定位；
//! 自動沒把握時，請使用者依序點四個位置，存下來當備援。
//!
//! 工具自己只會點「兌換碼」的 >> 和空白處，絕不點「确认」，也不輸入任何文字。
//! 全部成功才回傳新設定，其他情況都不改動原本的設定。

use crate::config::{Config, Detect, Point};
use crate::engine::Level;
use crate::flow::{Backend, Flow, Recorder, Stop, R, SCAN_HOME_MS};
use crate::layout::{Calibration, Layout, Rows, View};
use crate::locate;
use crate::screen::{self, Frame, Screen};

/// 手動校準每一步最多等多久
pub const STEP_TIMEOUT_MS: u64 = 60_000;
const POLL_MS: u64 = 60;
/// 手動校準時，哪些左鍵點擊要攔截、不傳給遊戲
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Guard {
    None,
    All,
    /// 只攔截這個範圍（畫面比例：左、上、右、下）
    Area((f64, f64, f64, f64)),
}

/// 手動校準需要的額外能力：顯示提示、接收使用者的點擊
pub trait Guide {
    /// 開始監聽滑鼠並顯示提示視窗
    fn guide_start(&mut self) -> Result<(), String>;
    /// 換到第 step 步。清掉之前還沒處理的點擊
    fn guide_show(&mut self, step: u8, text: &str, guard: Guard);
    /// 使用者在遊戲畫面上按下左鍵的位置
    fn guide_click(&mut self) -> Option<Point>;
    /// 停止監聽並關閉提示。重複呼叫沒有影響
    fn guide_end(&mut self);
}

/// 找到的畫面一、二與換算
struct Found {
    layout: Layout,
    home: Frame,
    dialog: Frame,
    detect: Detect,
    manual: bool,
}

/// 自動校準的結果。clicked：已經點過 >>，可能開著兌換視窗或別的頁面
enum Auto {
    Done(Box<Found>),
    Unsure { why: String, clicked: bool },
}

/// 校準並回傳新的設定。by_hand：直接請使用者點選；time 只用來顯示
pub fn run<B: Backend + Guide, C: Recorder>(b: &mut B, rec: &mut C, cfg: &Config, by_hand: bool, time: &str) -> R<Config> {
    let result = calibrate(b, rec, cfg, by_hand, time);
    b.guide_end();
    result.map_err(|e| {
        if let Some(r) = e.reading() {
            rec.log(format!("量測值：{r}"));
        }
        match e {
            Stop::User => Stop::Calibration(Level::Warn, "已取消校準".into()),
            Stop::Foreground(e) => Stop::Calibration(Level::Error, format!("{e}，校準途中不要切換視窗")),
            Stop::Pointer(e) | Stop::Error(e) => Stop::Calibration(Level::Error, e),
            Stop::NoReturn(_) => Stop::Calibration(Level::Error, "點了空白處，但畫面沒有回到「設定 → 其他」".into()),
            other => other,
        }
    })
}

fn fail<T>(why: impl Into<String>) -> R<T> {
    Err(Stop::Calibration(Level::Error, why.into()))
}

fn calibrate<B: Backend + Guide, C: Recorder>(b: &mut B, rec: &mut C, cfg: &Config, by_hand: bool, time: &str) -> R<Config> {
    let mut f = Flow::new(b, rec, cfg);
    let first = f.grab()?;
    if first.bgra.chunks_exact(4 * 97).all(|p| p[..3].iter().all(|&c| c < 4)) {
        return fail("擷取到的畫面是全黑的，請把遊戲改成無邊框視窗模式");
    }
    let found = if by_hand {
        manual(&mut f, false)?
    } else {
        f.rec.status("正在找「兌換碼」的按鈕，請不要動滑鼠。");
        match auto(&mut f)? {
            Auto::Done(found) => *found,
            Auto::Unsure { why, clicked } => {
                f.rec.log(format!("自動校準沒有把握（{why}），改成手動點選"));
                manual(&mut f, clicked)?
            }
        }
    };

    if found.home.size() != found.dialog.size() {
        return fail("校準途中遊戲畫面的大小改變了");
    }
    found.layout.check_blank().map_err(|e| Stop::Calibration(Level::Error, e))?;
    let (width, height) = found.home.size();
    let new = Config {
        points: found.layout.points.clone(),
        detect: found.detect.clone(),
        calibration: Some(Calibration {
            width,
            height,
            time: time.into(),
            manual: found.manual,
            rows: found.layout.rows,
            home: found.layout.home,
            dialog: found.layout.dialog,
        }),
        ..cfg.clone()
    }
    .validated()
    .map_err(|e| Stop::Calibration(Level::Error, e))?;

    // 用新的位置關掉視窗、確認真的回到設定，才算完成
    f.rec.status("正在關閉兌換視窗，確認位置正確。");
    f.rec.log(format!("校準位置：{}", found.layout.describe((width, height))));
    let mut last = Flow::new(f.b, f.rec, &new);
    last.layout = found.layout;
    // 手動校準時，使用者最後一下可能已經關掉視窗
    let closed = found.manual && last.wait_screen(Screen::Home, 1500)?.0;
    if !closed {
        last.go_home()?;
    }
    Ok(new)
}

fn auto<B: Backend + Guide, C: Recorder>(f: &mut Flow<B, C>) -> R<Auto> {
    if let Err((miss, _)) = f.scan_home(SCAN_HOME_MS)? {
        return Ok(Auto::Unsure { why: format!("設定畫面：{}", miss.reason()), clicked: false });
    }
    f.rec.status("找到了，正在打開兌換視窗。請不要動滑鼠。");
    f.click(f.layout.points.entry)?;
    match f.scan_dialog(f.cfg.delays.dialog_timeout_ms)? {
        Err((miss, _)) => Ok(Auto::Unsure { why: format!("兌換視窗：{}", miss.reason()), clicked: true }),
        Ok(dialog) => Ok(Auto::Done(Box::new(Found {
            layout: f.layout.clone(),
            home: f.home_frame.take().unwrap(),
            dialog,
            detect: f.cfg.detect.clone(),
            manual: false,
        }))),
    }
}

/// 等使用者點一下。等待期間持續擷取，回傳點擊前的畫面（新到舊）
fn next_click<B: Backend + Guide, C: Recorder>(f: &mut Flow<B, C>, end: u64) -> R<(Point, Vec<Frame>)> {
    let mut frames = vec![f.grab()?];
    loop {
        if let Some(p) = f.b.guide_click() {
            return Ok((p, frames));
        }
        if f.b.now_ms() >= end {
            return Err(Stop::Calibration(Level::Warn, "等太久沒有點選，已取消".into()));
        }
        f.wait(POLL_MS)?;
        let now = f.grab()?;
        frames.insert(0, now);
        frames.truncate(3);
    }
}

fn manual<B: Backend + Guide, C: Recorder>(f: &mut Flow<B, C>, clicked: bool) -> R<Found> {
    f.b.guide_start().map_err(Stop::Error)?;
    f.rec.status("請看遊戲畫面下方的提示，依序點 4 個位置。");

    // 1. >>（這一下會真的打開兌換視窗，所以要用點擊前的畫面）
    let first = f.grab()?;
    let text = if clicked {
        "剛才可能打開了別的頁面，請先手動關掉。回到「設定 → 其他」後，用左鍵點「兌換碼（兑换码）」那一列右邊的 >>"
    } else {
        "用左鍵點「兌換碼（兑换码）」那一列右邊的 >>"
    };
    f.b.guide_show(1, text, Guard::None);
    let end = f.b.now_ms() + STEP_TIMEOUT_MS;
    let (home, rows, hv, entry): (Frame, Rows, View, Point) = loop {
        let (p, mut frames) = next_click(f, end)?;
        frames.push(first.clone());
        if let Some((x, (rows, v))) = frames.into_iter().find_map(|x| locate::find_home_at(&x, p).ok().map(|v| (x, v))) {
            break (x, rows, v, p);
        }
        f.b.guide_show(
            1,
            "這裡不像「兌換碼」的按鈕。請關掉開著的視窗，把清單捲到最上面，再點「兌換碼（兑换码）」那一列右邊的 >>",
            Guard::None,
        );
    };

    // 2. 輸入框
    f.b.guide_show(2, "用左鍵點一下輸入框（不用輸入文字）", Guard::None);
    let end = f.b.now_ms() + STEP_TIMEOUT_MS;
    let (mut dialog, mut dv, input) = loop {
        let (p, _) = next_click(f, end)?;
        f.wait(150)?;
        let x = f.grab()?;
        match locate::find_dialog_at(&x, &hv, p, None) {
            Ok(v) => break (x, v, p),
            Err(_) => f.b.guide_show(2, "這裡不像輸入框。請確認兌換視窗開著，再點一下輸入框", Guard::None),
        }
    };

    // 3. 确认：攔截，不傳給遊戲
    f.b.guide_show(3, "用左鍵點「確認（确认）」。這一下會被攔住，不會送出", Guard::All);
    let end = f.b.now_ms() + STEP_TIMEOUT_MS;
    let confirm = loop {
        let (p, _) = next_click(f, end)?;
        if in_confirm(&dv, p) {
            break p;
        }
        // 可能是第 2 步對錯位置，用兩個點一起重新比對
        let x = f.grab()?;
        if let Ok(v) = locate::find_dialog_at(&x, &hv, input, Some(p)) {
            (dialog, dv) = (x, v);
            break p;
        }
        f.b.guide_show(3, "這裡不像「確認（确认）」。請再點一次（一樣會被攔住）", Guard::All);
    };

    // 4. 空白處。還是攔截「确认」附近，免得連點兩下
    let layout = |blank| {
        let mut l = Layout::new(rows, hv, dv);
        l.check_label = false; // 使用者親自指定的列
        l.points.entry = entry;
        l.points.input = input;
        l.points.confirm = confirm;
        l.points.blank = blank;
        l
    };
    let guard = Guard::Area(dv.rect(locate::CONFIRM));
    f.b.guide_show(4, "用左鍵點右下方的空白處，關掉兌換視窗", guard);
    let end = f.b.now_ms() + STEP_TIMEOUT_MS;
    let layout = loop {
        let l = layout(next_click(f, end)?.0);
        if l.check_blank().is_ok() {
            break l;
        }
        f.b.guide_show(4, "這裡離按鈕太近。請點右下方空白的地方（對話框下面、底部按鈕上面）", guard);
    };
    f.b.guide_end();

    match locate::thresholds(&home, &dialog, &layout, &f.cfg.detect) {
        Some(detect) => Ok(Found { layout, home, dialog, detect, manual: true }),
        None => {
            // 寫進紀錄，才知道是哪一項不符合
            for (name, x) in [("設定畫面", &home), ("兌換視窗", &dialog)] {
                let r = screen::read(x, &f.cfg.detect, &layout);
                f.rec.log(format!("量測值（{name}）：{}", r.describe()));
            }
            fail("位置都點對了，但畫面的明暗和預期不同，無法可靠辨識。請先關閉 HDR、夜間模式或濾鏡再試；沒有開這些的話，請回報 RedeemHelper.log")
        }
    }
}

fn in_confirm(dialog: &View, p: Point) -> bool {
    let (x, y) = dialog.invert(p);
    let r = locate::CONFIRM;
    (r.0..r.2).contains(&x) && (r.1..r.3).contains(&y)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::codes::Which;
    use crate::fake;
    use crate::flow::tests::{Case, FakeGame, Game, Outcome};

    /// 手動校準時模擬使用者：每一步點哪裡（真實排版的基準座標；true 表示用對話框的換算）
    #[derive(Default)]
    pub struct User {
        /// 依序點擊，每個 guide_show 之後點一下
        clicks: Vec<(bool, f64, f64)>,
        shown: Vec<(u8, Guard)>,
        active: bool,
        ends: u32,
        /// 這個時間之後才點
        waiting: Option<u64>,
        guard: Option<Guard>,
    }

    impl Guide for FakeGame {
        fn guide_start(&mut self) -> Result<(), String> {
            self.user.active = true;
            Ok(())
        }
        fn guide_show(&mut self, step: u8, _: &str, guard: Guard) {
            assert!(self.user.active);
            self.user.shown.push((step, guard));
            self.user.guard = Some(guard);
            self.user.waiting = Some(self.t + 400);
        }
        fn guide_click(&mut self) -> Option<Point> {
            if self.user.clicks.is_empty() || self.t < self.user.waiting? {
                return None;
            }
            self.user.waiting = None;
            let (in_dialog, x, y) = self.user.clicks.remove(0);
            let p = if in_dialog { &self.truth.dialog } else { &self.truth.home }.point(x, y);
            let swallowed = match self.user.guard.unwrap() {
                Guard::None => false,
                Guard::All => true,
                Guard::Area(r) => (r.0..r.2).contains(&p.x) && (r.1..r.3).contains(&p.y),
            };
            if !swallowed {
                self.cursor = Some(p);
                self.clicked();
            }
            Some(p)
        }
        fn guide_end(&mut self) {
            self.user.active = false;
            self.user.ends += 1;
        }
    }

    const FOUR: [(bool, f64, f64); 4] =
        [(false, 1085.0, 349.0), (true, 800.0, 575.0), (true, 1100.0, 740.0), (true, 1600.0, 850.0)];

    fn game(size: (usize, usize), ui: f64) -> FakeGame {
        game_rows(Rows::Three, size, ui)
    }

    fn game_rows(rows: Rows, size: (usize, usize), ui: f64) -> FakeGame {
        let mut g = FakeGame::new(&[("GOOD1", Outcome::AutoClose), ("GIFT1", Outcome::Reward(1))]);
        g.size = size;
        g.truth = fake::arrange_rows(rows, size, ui);
        g
    }

    fn calibrated(c: &mut Case) -> R<Config> {
        calibrated_by(c, false)
    }

    fn calibrated_by(c: &mut Case, by_hand: bool) -> R<Config> {
        let cfg = c.g.cfg.clone();
        let r = run(&mut c.g, &mut c.rec, &cfg, by_hand, "12-28 14:00");
        // 不論結果：沒送出碼、沒按任何鍵、沒點到別的東西、滑鼠放開、監聽已停止
        assert!(c.g.submitted.is_empty(), "校準時按到确认");
        assert!(!c.g.events.iter().any(|e| e.starts_with("vk") || e.starts_with('u')), "{:?}", c.g.events);
        assert!(c.g.stray.is_empty() && c.g.down.is_empty() && !c.g.user.active);
        assert!(c.g.user.ends > 0);
        assert_eq!(c.g.clipboard, "原本的內容");
        r
    }

    fn clicks(g: &FakeGame) -> usize {
        g.events.iter().filter(|e| *e == "left").count()
    }

    /// 自動校準後，用新設定完整兌換一輪
    #[test]
    fn auto_then_redeem() {
        for (rows, size, ui) in [
            (Rows::Three, (960, 600), 1.0),
            (Rows::Two, (960, 600), 1.0),
            (Rows::Two, (1290, 540), 1.0),
            (Rows::Three, (960, 540), 0.85),
            (Rows::Three, (960, 540), 1.15),
        ] {
            let mut c = Case::new("cal-auto", "GOOD1 BAD1 GIFT1", game_rows(rows, size, ui));
            let new = calibrated(&mut c).unwrap_or_else(|e| panic!("{size:?} {ui} {e:?}"));
            assert_eq!(clicks(&c.g), 2, "只點 >> 和空白處");
            assert_eq!(c.g.state, Game::Home);
            let k = new.calibration.clone().unwrap();
            assert_eq!((k.width, k.height, k.manual, k.rows), (size.0, size.1, false, rows));
            // 存檔再讀回來，用在同比例的另一個解析度
            c.g.cfg = crate::config::parse(&crate::config::render(&new).unwrap()).unwrap();
            c.g.size = (size.0 * 5 / 4, size.1 * 5 / 4);
            assert_eq!(c.run(Which::Pending), Ok(()), "{size:?} {ui}");
            assert_eq!(c.g.submitted, ["GOOD1", "BAD1", "GIFT1"]);
        }
    }

    /// 自動不成功時由使用者點四個位置，「确认」不會傳給遊戲
    #[test]
    fn manual_then_redeem() {
        let mut g = game((960, 600), 1.0);
        g.haze = Some((90.0, 0.35)); // 像 HDR 一樣壓低對比，自動認不出來
        g.user.clicks = FOUR.to_vec();
        let mut c = Case::new("manual", "GOOD1 BAD1", g);
        let new = calibrated(&mut c).unwrap();
        assert_eq!(clicks(&c.g), 0, "視窗已由使用者關掉，工具沒有點任何東西");
        assert_eq!(c.g.user.shown.iter().map(|s| s.0).collect::<Vec<_>>(), [1, 2, 3, 4]);
        assert_eq!(c.g.user.shown[2].1, Guard::All);
        assert!(new.calibration.as_ref().unwrap().manual);
        assert_ne!(new.detect, Config::default().detect);
        c.g.cfg = new;
        assert_eq!(c.run(Which::Pending), Ok(()));
        assert_eq!(c.g.submitted, ["GOOD1", "BAD1"]);
    }

    /// 換到前兩列開關停用的帳號：自動、手動校準都能完成，也能兌換
    #[test]
    fn disabled_switches_account() {
        for rows in Rows::ALL {
            for by_hand in [false, true] {
                let mut g = game_rows(rows, (960, 540), 1.0);
                g.home_shot = Some(fake::disabled(&fake::home_in(g.size, &g.truth), &g.truth, 2));
                let y = rows.entry_y();
                g.user.clicks = vec![(false, 1085.0 + rows.dx(), y + 6.0), FOUR[1], FOUR[2], FOUR[3]];
                let mut c = Case::new("disabled", "GOOD1 BAD1", g);
                let new = calibrated_by(&mut c, by_hand).unwrap();
                assert_eq!(new.calibration.as_ref().unwrap().manual, by_hand);
                assert_eq!(new.detect, Config::default().detect, "不用改門檻");
                c.g.cfg = new;
                assert_eq!(c.run(Which::Pending), Ok(()));
                assert_eq!(c.g.submitted, ["GOOD1", "BAD1"]);
            }
        }
    }

    /// 兩列版型也能手動校準；直接選手動時工具不會自己點 >>
    #[test]
    fn by_hand_on_two_rows() {
        let mut g = game_rows(Rows::Two, (960, 600), 1.0);
        g.user.clicks = vec![(false, 1078.0, 278.0), FOUR[1], FOUR[2], FOUR[3]];
        let mut c = Case::new("byhand", "GOOD1", g);
        let k = calibrated_by(&mut c, true).unwrap().calibration.unwrap();
        assert!(k.manual && k.rows == Rows::Two);
        assert_eq!(clicks(&c.g), 0);
    }

    /// 點錯會請使用者重點；第 4 步再點到「确认」也會攔住
    #[test]
    fn manual_retries_wrong_clicks() {
        let mut g = game((960, 600), 1.0);
        g.haze = Some((90.0, 0.35));
        g.user.clicks = vec![
            (false, 1500.0, 500.0), // 空白處
            FOUR[0],
            (true, 1000.0, 450.0), // 標題
            FOUR[1],
            (true, 1400.0, 640.0), // 不是确认
            FOUR[2],
            FOUR[2], // 連點第二下
            FOUR[3],
        ];
        let mut c = Case::new("retry", "GOOD1", g);
        calibrated(&mut c).unwrap();
        assert_eq!(c.g.user.shown.iter().map(|s| s.0).collect::<Vec<_>>(), [1, 1, 2, 2, 3, 3, 4, 4]);
    }

    /// 自動找到設定、但沒等到兌換視窗 → 改由使用者點，仍可完成
    #[test]
    fn falls_back_when_dialog_is_unclear() {
        let mut g = game((960, 600), 1.0);
        g.entry_dead_once = true;
        g.user.clicks = FOUR.to_vec();
        let mut c = Case::new("fallback", "GOOD1", g);
        assert!(calibrated(&mut c).unwrap().calibration.unwrap().manual);
        assert_eq!(clicks(&c.g), 1);
    }

    #[test]
    fn wrong_screen_times_out_without_clicking() {
        let mut g = game((960, 600), 1.0);
        g.state = Game::Stuck;
        let mut c = Case::new("wrong", "GOOD1", g);
        assert!(matches!(calibrated(&mut c), Err(Stop::Calibration(Level::Warn, _))));
        assert_eq!(clicks(&c.g), 0);
        assert!(c.g.t >= STEP_TIMEOUT_MS);
    }

    #[test]
    fn black_screen_is_explained() {
        let mut g = game((960, 600), 1.0);
        g.haze = Some((0.0, 0.0));
        let mut c = Case::new("black", "GOOD1", g);
        let Err(Stop::Calibration(_, why)) = calibrated(&mut c) else { panic!() };
        assert!(why.contains("無邊框"));
    }

    /// 任何時間點取消或切走視窗，都不會回傳新設定，也不會再送輸入
    #[test]
    fn cancel_or_blur_at_any_time() {
        for manual in [false, true] {
            let make = || {
                let mut g = game((640, 400), 1.0);
                if manual {
                    g.haze = Some((90.0, 0.35));
                    g.user.clicks = FOUR.to_vec();
                }
                g
            };
            let mut t = 0;
            loop {
                let mut g = make();
                g.stop_at = Some(t);
                let mut c = Case::new("cal-cancel", "GOOD1", g);
                match calibrated(&mut c) {
                    Ok(_) => break,
                    Err(e) => assert!(matches!(e, Stop::Calibration(Level::Warn, _)), "{e:?}"),
                }
                assert!(c.g.t <= t + 20);
                t += 170;
            }
            assert!(t > 500);
        }
        for n in 0..4 {
            let mut g = game((640, 400), 1.0);
            g.blur_after = Some(n);
            let mut c = Case::new("cal-blur", "GOOD1", g);
            assert!(matches!(calibrated(&mut c), Err(Stop::Calibration(Level::Error, _))));
            assert_eq!(c.g.events.len(), n);
        }
    }
}
