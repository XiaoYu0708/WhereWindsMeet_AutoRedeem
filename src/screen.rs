//! 畫面辨識：從擷取的畫面取樣，判斷目前是「設定 → 其他」還是「兌換獎勵」視窗。
//! 區域都用 2000x1125 截圖的座標描述，取樣時依 Layout 換算成實際大小。

use crate::config::Detect;
use crate::layout::{Layout, Rect, Rows};

/// 遊戲視窗工作區的畫面，BGRA、由上而下
#[derive(Clone)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub bgra: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// 畫面一：設定 → 其他
    Home,
    /// 畫面二：兌換獎勵視窗
    Dialog,
    Other,
}

impl Screen {
    pub fn label(self) -> &'static str {
        match self {
            Screen::Home => "設定 → 其他",
            Screen::Dialog => "兌換視窗",
            Screen::Other => "其他畫面",
        }
    }
}

// ---- 共用
/// 右側空白的取樣區。用右上（乾淨），不用實際點擊的右下（有雪花雜訊）
const BLANK: Rect = (1500.0, 180.0, 1850.0, 330.0);
const BAR: Rect = (1400.0, 15.0, 1800.0, 80.0); // 頂部深色列（分頁右邊沒有字的一段）
// ---- 畫面一
/// 「帳戶資訊」標題下的橫線。清單捲動時不會剛好在這裡，用來確認在最上面
const TITLE_LINE: f64 = 224.0;
const TITLE_COLUMNS: [(f64, f64); 4] = [(300.0, 480.0), (480.0, 660.0), (660.0, 840.0), (840.0, 1040.0)];
/// 「兌換碼」三個字只到 x=222；「用戶中心」「帳號綁定」四個字會佔到這一段。簡繁體都一樣
const FOURTH_CHAR: (f64, f64) = (229.0, 247.0);
/// 清單左邊，正常是乾淨的底圖；有東西就是被語音名單等覆蓋層蓋住
const LEFT_MARGIN: (f64, f64) = (30.0, 120.0);
/// 四列開關至少要認出幾列。有些帳號的前幾列是停用的，兩邊一樣淺，看不出深色的一邊
pub const SWITCHES_MIN: usize = 1;
// ---- 畫面二
const INPUT_BOX: Rect = (930.0, 552.0, 1330.0, 592.0);
const INPUT_SIDE: Rect = (1380.0, 552.0, 1600.0, 592.0);
const KEY_ESC: Rect = (870.0, 726.0, 912.0, 732.0);
const KEY_SPACE: Rect = (1005.0, 726.0, 1074.0, 732.0);
const KEY_STRIP: Rect = (1200.0, 720.0, 1500.0, 752.0);
/// 輸入框裡文字會出現的範圍
const INPUT_TEXT: Rect = (684.0, 552.0, 1336.0, 593.0);

pub fn luma(p: &[u8]) -> f64 {
    p[2] as f64 * 0.299 + p[1] as f64 * 0.587 + p[0] as f64 * 0.114
}

impl Frame {
    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// r 是畫面比例（0–1），超出畫面的部分略過
    pub fn pixels(&self, r: Rect) -> impl Iterator<Item = &[u8]> {
        let at = |v: f64, n: usize| ((v * n as f64).round().max(0.0) as usize).min(n);
        let (x0, y0) = (at(r.0, self.width), at(r.1, self.height));
        let (x1, y1) = (at(r.2, self.width).max(x0), at(r.3, self.height));
        (y0..y1).flat_map(move |y| {
            let row = &self.bgra[y * self.width * 4..][..self.width * 4];
            row[x0 * 4..x1 * 4].chunks_exact(4)
        })
    }

    fn mean(&self, r: Rect) -> f64 {
        let (sum, n) = self.pixels(r).fold((0.0, 0usize), |(s, n), p| (s + luma(p), n + 1));
        if n == 0 { 0.0 } else { sum / n as f64 }
    }

    /// 中位數：少數像素被覆蓋層的文字蓋住也不受影響
    fn median(&self, r: Rect) -> f64 {
        let (mut hist, mut n) = ([0usize; 256], 0);
        for p in self.pixels(r) {
            hist[luma(p) as usize] += 1;
            n += 1;
        }
        let mut seen = 0;
        hist.iter().position(|c| { seen += c; seen * 2 > n }).unwrap_or(0) as f64
    }

    /// 縮小到寬度不超過 max_w（整數倍平均），用來存截圖
    pub fn shrink_rgb(&self, max_w: usize) -> (u32, u32, Vec<u8>) {
        let k = self.width.div_ceil(max_w).max(1);
        let (w, h) = (self.width / k, self.height / k);
        let mut out = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0u32; 3];
                for dy in 0..k {
                    for dx in 0..k {
                        let i = ((y * k + dy) * self.width + x * k + dx) * 4;
                        for (c, s) in sum.iter_mut().enumerate() {
                            *s += self.bgra[i + 2 - c] as u32;
                        }
                    }
                }
                out.extend(sum.map(|s| (s / (k * k) as u32) as u8));
            }
        }
        (w as u32, h as u32, out)
    }
}

/// 一次取樣的量測值與判斷結果
#[derive(Clone, Debug)]
pub struct Reading {
    pub screen: Screen,
    pub blank: f64,
    pub bar: f64,
    /// 每一列的方塊位置比左邊亮多少
    pub buttons: Vec<f64>,
    /// 不該有方塊的位置（上面、下面、標題列）
    pub gaps: [f64; 3],
    /// 四列開關的深淺比。可以使用的開關一定有一邊是深色；停用的接近 1
    pub toggles: [f64; 4],
    /// 「帳戶資訊」橫線比上下暗多少
    pub title: f64,
    /// 「兌換碼」那一列的文字寬度符合；被覆蓋層蓋住時不檢查
    pub label: bool,
    pub input: f64,
    pub esc: f64,
    pub space: f64,
}

impl Reading {
    pub fn is_black(&self) -> bool {
        self.blank < 3.0 && self.bar < 3.0
    }

    pub fn describe(&self) -> String {
        let j = |v: &[f64], d: usize| v.iter().map(|x| format!("{x:.d$}")).collect::<Vec<_>>().join("/");
        format!(
            "{}｜空白處 {:.0}、頂部列 {:.0}、>> 對比 {}、其他列 {}、開關比 {}、標題線 {:.0}、文字{}、輸入框 {:.0}、Esc {:.0}、Space {:.0}",
            self.screen.label(), self.blank, self.bar, j(&self.buttons, 0), j(&self.gaps, 0), j(&self.toggles, 2),
            self.title, if self.label { "相符" } else { "不符" },
            self.input, self.esc, self.space
        )
    }
}

/// 右側空白與頂部深色列的取樣區。介面放大到超出畫面時往左收
fn right_side(r: Rect, l: &Layout, min_x: f64, max: f64) -> Rect {
    let mut out = l.home.rect(r);
    if out.2 > max {
        out.0 = l.home.to_x(min_x).max(max - (out.2 - out.0));
        out.2 = max;
    }
    out
}

pub fn read(f: &Frame, d: &Detect, l: &Layout) -> Reading {
    let (rows, dx) = (l.rows, l.rows.dx());
    // 清單右側的內容，水平位置隨版型略有不同
    let list = |r: Rect| f.mean(l.home.rect((r.0 + dx, r.1, r.2 + dx, r.3)));
    let dialog = |r: Rect| f.mean(l.dialog.rect(r));
    // 上緣與下緣都要是亮的，清單捲動半列時才不會誤判
    let button = |y: f64| {
        let edges = list((1062.0, y - 17.0, 1096.0, y - 10.0)).min(list((1062.0, y + 10.0, 1096.0, y + 17.0)));
        edges - list((1000.0, y - 17.0, 1045.0, y + 17.0))
    };
    let toggle = |y: f64| {
        let (a, b) = (list((710.0, y - 21.0, 770.0, y + 21.0)), list((1045.0, y - 21.0, 1105.0, y + 21.0)));
        a.min(b) / a.max(b).max(1.0)
    };
    let strip = dialog(KEY_STRIP);
    // 對話框較高時，空白處取樣不可以碰到它
    let mut blank = right_side(BLANK, l, 1200.0, 0.97);
    blank.3 = blank.3.min(l.dialog.to_y(355.0));
    let mut r = Reading {
        screen: Screen::Other,
        blank: f.median(blank),
        bar: f.median(right_side(BAR, l, 1320.0, 0.9)),
        buttons: rows.buttons().iter().map(|&y| button(y)).collect(),
        gaps: rows.gaps().map(button),
        toggles: rows.switches().map(toggle),
        title: title_line(f, l),
        label: !l.check_label || label_matches(f, l),
        input: dialog(INPUT_BOX) - dialog(INPUT_SIDE),
        esc: dialog(KEY_ESC) - strip,
        space: dialog(KEY_SPACE) - strip,
    };
    // 三列版型的「兌換碼」那格可能因滑鼠停留而變色，其他格都在就夠了；兩列時每一格都要在。
    // 上下與標題列沒有方塊、標題線在原位、開關列對得上，就能確定版型正確而且沒有捲動
    let is_home = r.blank >= d.blank_bright_min
        && r.bar <= d.bar_dark_max
        && r.buttons.iter().enumerate().all(|(i, &b)| b >= d.button_contrast || (rows == Rows::Three && i == 1))
        && r.gaps.iter().all(|&g| g < d.button_contrast)
        && r.title >= d.button_contrast * 0.4
        && r.label
        && r.toggles.iter().filter(|&&t| t <= d.toggle_ratio_max).count() >= SWITCHES_MIN;
    let is_dialog = r.blank <= d.blank_dark_max
        && r.bar <= d.bar_dark_max
        && r.input >= d.input_contrast
        && r.esc >= d.keycap_contrast
        && r.space >= d.keycap_contrast;
    r.screen = match (is_home, is_dialog) {
        (true, false) => Screen::Home,
        (false, true) => Screen::Dialog,
        _ => Screen::Other,
    };
    r
}

/// 標題線最暗的一列比上下暗多少。分四段取第二大與第三大的平均，部分被蓋住也沒關係
fn title_line(f: &Frame, l: &Layout) -> f64 {
    let mut v = TITLE_COLUMNS.map(|(x0, x1)| {
        let mean = |a: f64, b: f64| f.mean(l.home.rect((x0, a, x1, b)));
        let (_, top, _, bottom) = l.home.rect((0.0, TITLE_LINE - 4.5, 0.0, TITLE_LINE + 4.5));
        let h = f.height as f64;
        let darkest = ((top * h).round() as usize..=(bottom * h).round() as usize)
            .map(|y| f.mean((l.home.to_x(x0), y as f64 / h, l.home.to_x(x1), (y + 1) as f64 / h)))
            .fold(255.0, f64::min);
        mean(TITLE_LINE - 13.0, TITLE_LINE - 7.0).min(mean(TITLE_LINE + 8.0, TITLE_LINE + 14.0)) - darkest
    });
    v.sort_by(f64::total_cmp);
    (v[1] + v[2]) / 2.0
}

/// 某一段的明暗差
fn spread(f: &Frame, l: &Layout, x: (f64, f64), y: (f64, f64)) -> f64 {
    let (lo, hi) = f
        .pixels(l.home.rect((x.0, y.0, x.1, y.1)))
        .fold((255.0f64, 0.0f64), |(lo, hi), p| (lo.min(luma(p)), hi.max(luma(p))));
    hi - lo
}

fn label_matches(f: &Frame, l: &Layout) -> bool {
    let y = l.rows.entry_y();
    let covered = spread(f, l, LEFT_MARGIN, (y - 30.0, y + 30.0)) > 35.0;
    covered || spread(f, l, FOURTH_CHAR, (y - 12.0, y + 12.0)) < 30.0
}

/// 輸入前後，輸入框內有明顯變化的像素百分比
pub fn typed_change(before: &Frame, after: &Frame, l: &Layout) -> f64 {
    let area = l.dialog.rect(INPUT_TEXT);
    let (mut changed, mut n) = (0usize, 0usize);
    for (a, b) in before.pixels(area).zip(after.pixels(area)) {
        n += 1;
        changed += ((luma(a) - luma(b)).abs() > 18.0) as usize;
    }
    if n == 0 { 0.0 } else { changed as f64 * 100.0 / n as f64 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{self, fixture, load, plain, scrolled};
    use crate::layout::View;

    fn screen(f: &Frame) -> Screen {
        screen_as(f, Rows::Three)
    }

    fn screen_as(f: &Frame, rows: Rows) -> Screen {
        let v = View::guess(f.size());
        let l = Layout::new(rows, v, v);
        let r = read(f, &Detect::default(), &l);
        println!("{}", r.describe());
        r.screen
    }

    #[test]
    fn real_screens_are_recognised() {
        assert_eq!(screen(&fixture("home.png")), Screen::Home);
        assert_eq!(screen(&fixture("dialog.png")), Screen::Dialog);
        assert_eq!(screen(&fixture("home-16x10.png")), Screen::Home);
        assert_eq!(screen_as(&fixture("home-two-rows.png"), Rows::Two), Screen::Home);
    }

    /// 兩種版型不會互相誤認，捲動剛好一列也不會
    #[test]
    fn row_variants_are_not_confused() {
        assert_eq!(screen(&fixture("home-two-rows.png")), Screen::Other);
        for name in ["home.png", "home-16x10.png"] {
            assert_eq!(screen_as(&fixture(name), Rows::Two), Screen::Other);
            assert_eq!(screen_as(&scrolled(&fixture(name), 70.0), Rows::Two), Screen::Other);
        }
    }

    /// 只靠文字寬度也能分出「兌換碼」與四個字的列
    #[test]
    fn label_width_tells_rows_apart() {
        for (name, ys) in [
            ("home.png", vec![(273.0, false), (343.0, true), (413.0, false)]),
            ("home-two-rows.png", vec![(273.0, true), (343.0, false)]),
        ] {
            let f = fixture(name);
            for (y, want) in ys {
                // 把那一列移到三列版型的「兌換碼」位置來檢查
                let mut v = View::guess(f.size());
                v.y = v.to_y(y) - v.to_y(343.0);
                assert_eq!(label_matches(&f, &Layout::new(Rows::Three, v, v)), want, "{name} {y}");
            }
        }
    }

    /// 用未縮小的原始截圖（或實機擷取）驗證：設定 REDEEM_SHOT_HOME / REDEEM_SHOT_DIALOG / REDEEM_SHOT_HOME_16X10
    #[test]
    #[ignore]
    fn original_screenshots() {
        for (var, want) in [
            ("REDEEM_SHOT_HOME", Screen::Home),
            ("REDEEM_SHOT_DIALOG", Screen::Dialog),
            ("REDEEM_SHOT_HOME_16X10", Screen::Home),
        ] {
            assert_eq!(screen(&load(std::env::var(var).expect(var).as_ref())), want);
        }
    }

    #[test]
    fn fake_screens_match_real_ones() {
        assert_eq!(screen(&fake::home()), Screen::Home);
        assert_eq!(screen(&fake::dialog(0)), Screen::Dialog);
        assert_eq!(screen(&fake::dialog(12)), Screen::Dialog);
    }

    #[test]
    fn other_screens_are_not_home() {
        // 同一頁但清單捲動過（「>>」按鈕已不在原位，捲一列時原位變成「账号绑定」）
        for name in ["home.png", "home-16x10.png"] {
            for dy in [15.0, 30.0, 50.0, 70.0, 140.0, 224.0] {
                assert_eq!(screen(&scrolled(&fixture(name), dy)), Screen::Other, "{name} 捲動 {dy}");
            }
        }
        // 同樣的底圖與頂部列，但清單是空的（其他設定分頁）
        let mut empty = fixture("home.png");
        empty.fill((120.0, 160.0, 1130.0, 970.0), 212);
        assert_eq!(screen(&empty), Screen::Other);
        // 整頁都是「>>」
        let mut all = fake::home();
        all.fill((1058.0, 476.0, 1101.0, 518.0), 242);
        assert_eq!(screen(&all), Screen::Other);
        for v in [0, 60, 128, 215, 255] {
            assert_eq!(screen(&Frame::solid(1280, 720, v)), Screen::Other, "純色 {v}");
        }
    }

    #[test]
    fn dimmed_page_without_dialog_is_other() {
        // 半透明遮罩＋別的彈窗：變暗但沒有輸入框和按鍵圖示
        let mut f = fixture("dialog.png");
        f.fill((0.0, 363.0, 2000.0, 761.0), 45);
        assert_eq!(screen(&f), Screen::Other);
    }

    #[test]
    fn typed_text_is_detected() {
        let l = plain();
        assert_eq!(typed_change(&fake::dialog(0), &fake::dialog(0), &l), 0.0);
        assert!(typed_change(&fake::dialog(0), &fake::dialog(4), &l) > 1.0);
        // 只有游標閃爍不算
        let mut caret = fake::dialog(0);
        caret.fill((690.0, 558.0, 692.0, 586.0), 230);
        assert!(typed_change(&fake::dialog(0), &caret, &l) < Detect::default().typed_percent);
    }

    #[test]
    fn shrink_keeps_colour_order() {
        let f = Frame { width: 4, height: 2, bgra: [10, 20, 30, 255].repeat(8) };
        assert_eq!(f.shrink_rgb(2), (2, 1, [30, 20, 10].repeat(2)));
    }
}
