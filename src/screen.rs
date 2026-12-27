//! 畫面辨識：從擷取的畫面取樣，判斷目前是「設定 → 其他」還是「兌換獎勵」視窗。
//! 區域都用 2000x1125 截圖的座標描述，取樣時換算成實際大小。

use crate::config::{Detect, REF_H, REF_W};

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

type Rect = (f64, f64, f64, f64);

// ---- 共用
/// 右側空白的取樣區。用右上（乾淨），不用實際點擊的右下（有雪花雜訊）
const BLANK: Rect = (1500.0, 180.0, 1850.0, 330.0);
const BAR: Rect = (1400.0, 15.0, 1800.0, 80.0); // 頂部深色列（分頁右邊沒有字的一段）
// ---- 畫面一：「>>」白色方塊（只取圖示上下的純白部分）與它左邊的底色
const ROW_USER: f64 = 273.0; // 用户中心
const ROW_CODE: f64 = 343.0; // 兑换码
const ROW_BIND: f64 = 413.0; // 账号绑定
const ROW_HEADER: f64 = 497.0; // 「安全设置」標題列：這裡不該有方塊
const TOGGLE_ROWS: [f64; 4] = [577.0, 647.0, 717.0, 787.0];
// ---- 畫面二
const INPUT_BOX: Rect = (930.0, 552.0, 1330.0, 592.0);
const INPUT_SIDE: Rect = (1380.0, 552.0, 1600.0, 592.0);
const KEY_ESC: Rect = (870.0, 726.0, 912.0, 732.0);
const KEY_SPACE: Rect = (1005.0, 726.0, 1074.0, 732.0);
const KEY_STRIP: Rect = (1200.0, 720.0, 1500.0, 752.0);
/// 輸入框裡文字會出現的範圍
const INPUT_TEXT: Rect = (684.0, 552.0, 1336.0, 593.0);

fn luma(p: &[u8]) -> f64 {
    p[2] as f64 * 0.299 + p[1] as f64 * 0.587 + p[0] as f64 * 0.114
}

impl Frame {
    fn pixels(&self, r: Rect) -> impl Iterator<Item = &[u8]> {
        let at = |v: f64, full: f64, n: usize| ((v / full * n as f64).round() as usize).min(n);
        let (x0, x1) = (at(r.0, REF_W, self.width), at(r.2, REF_W, self.width));
        let (y0, y1) = (at(r.1, REF_H, self.height), at(r.3, REF_H, self.height));
        (y0..y1).flat_map(move |y| {
            let row = &self.bgra[y * self.width * 4..][..self.width * 4];
            row[x0 * 4..x1 * 4].chunks_exact(4)
        })
    }

    fn mean(&self, r: Rect) -> f64 {
        let (sum, n) = self.pixels(r).fold((0.0, 0usize), |(s, n), p| (s + luma(p), n + 1));
        if n == 0 { 0.0 } else { sum / n as f64 }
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
    /// 用户中心／兑换码／账号绑定／標題列：方塊位置比左邊亮多少
    pub buttons: [f64; 4],
    /// 四列開關的深淺比（一定有一邊是深色）
    pub toggles: [f64; 4],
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
            "{}｜空白處 {:.0}、頂部列 {:.0}、>> 對比 {}、開關比 {}、輸入框 {:.0}、Esc {:.0}、Space {:.0}",
            self.screen.label(), self.blank, self.bar, j(&self.buttons, 0), j(&self.toggles, 2),
            self.input, self.esc, self.space
        )
    }
}

pub fn read(f: &Frame, d: &Detect) -> Reading {
    // 上緣與下緣都要是亮的，清單捲動半列時才不會誤判
    let button = |y: f64| {
        let edges = f.mean((1062.0, y - 17.0, 1096.0, y - 10.0)).min(f.mean((1062.0, y + 10.0, 1096.0, y + 17.0)));
        edges - f.mean((1000.0, y - 17.0, 1045.0, y + 17.0))
    };
    let toggle = |y: f64| {
        let (a, b) = (f.mean((710.0, y - 21.0, 770.0, y + 21.0)), f.mean((1045.0, y - 21.0, 1105.0, y + 21.0)));
        a.min(b) / a.max(b).max(1.0)
    };
    let strip = f.mean(KEY_STRIP);
    let mut r = Reading {
        screen: Screen::Other,
        blank: f.mean(BLANK),
        bar: f.mean(BAR),
        buttons: [ROW_USER, ROW_CODE, ROW_BIND, ROW_HEADER].map(button),
        toggles: TOGGLE_ROWS.map(toggle),
        input: f.mean(INPUT_BOX) - f.mean(INPUT_SIDE),
        esc: f.mean(KEY_ESC) - strip,
        space: f.mean(KEY_SPACE) - strip,
    };
    let has_button = |i: usize| r.buttons[i] >= d.button_contrast;
    // 「兑换码」那格可能因滑鼠停留而變色，所以不列入必要條件；
    // 上下兩格都在、標題列沒有方塊，就能確定清單沒有被捲動
    let home = r.blank >= d.blank_bright_min
        && r.bar <= d.bar_dark_max
        && has_button(0)
        && has_button(2)
        && !has_button(3)
        && r.toggles.iter().filter(|&&t| t <= d.toggle_ratio_max).count() >= 3;
    let dialog = r.blank <= d.blank_dark_max
        && r.bar <= d.bar_dark_max
        && r.input >= d.input_contrast
        && r.esc >= d.keycap_contrast
        && r.space >= d.keycap_contrast;
    r.screen = match (home, dialog) {
        (true, false) => Screen::Home,
        (false, true) => Screen::Dialog,
        _ => Screen::Other,
    };
    r
}

/// 輸入前後，輸入框內有明顯變化的像素百分比
pub fn typed_change(before: &Frame, after: &Frame) -> f64 {
    let (mut changed, mut n) = (0usize, 0usize);
    for (a, b) in before.pixels(INPUT_TEXT).zip(after.pixels(INPUT_TEXT)) {
        n += 1;
        changed += ((luma(a) - luma(b)).abs() > 18.0) as usize;
    }
    if n == 0 { 0.0 } else { changed as f64 * 100.0 / n as f64 }
}

/// 測試用的假畫面
#[cfg(test)]
pub mod fake {
    use super::*;

    impl Frame {
        pub fn solid(w: usize, h: usize, v: u8) -> Self {
            Self { width: w, height: h, bgra: [v, v, v, 255].repeat(w * h) }
        }

        pub fn fill(&mut self, r: Rect, v: u8) {
            let (w, h) = (self.width as f64, self.height as f64);
            let (x0, x1) = ((r.0 / REF_W * w).round() as usize, (r.2 / REF_W * w).round() as usize);
            for y in (r.1 / REF_H * h).round() as usize..(r.3 / REF_H * h).round() as usize {
                for x in x0..x1 {
                    self.bgra[(y * self.width + x) * 4..][..3].fill(v);
                }
            }
        }
    }

    pub fn home() -> Frame {
        let mut f = Frame::solid(1000, 562, 215);
        f.fill((0.0, 0.0, REF_W, 108.0), 29);
        for y in [ROW_USER, ROW_CODE, ROW_BIND] {
            f.fill((1058.0, y - 21.0, 1101.0, y + 21.0), 242);
        }
        for y in TOGGLE_ROWS {
            f.fill((704.0, y - 27.0, 908.0, y + 27.0), 112);
        }
        f
    }

    pub fn dialog(text_len: usize) -> Frame {
        let mut f = Frame::solid(1000, 562, 62);
        f.fill((0.0, 0.0, REF_W, 108.0), 18);
        f.fill((0.0, 363.0, REF_W, 712.0), 51);
        f.fill((0.0, 712.0, REF_W, 761.0), 37);
        f.fill((678.0, 547.0, 1341.0, 597.0), 74);
        f.fill((867.0, 723.0, 915.0, 752.0), 165);
        f.fill((1002.0, 723.0, 1077.0, 752.0), 165);
        for i in 0..text_len {
            let x = 690.0 + i as f64 * 16.0;
            f.fill((x, 560.0, x + 8.0, 584.0), 230);
        }
        f
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 由使用者截圖縮小、塗掉玩家 ID 後的版本
    fn fixture(name: &str) -> Frame {
        load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name))
    }

    fn load(p: &std::path::Path) -> Frame {
        let img = image::open(p).unwrap().to_rgba8();
        let (width, height) = (img.width() as usize, img.height() as usize);
        let mut bgra = img.into_raw();
        bgra.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
        Frame { width, height, bgra }
    }

    fn screen(f: &Frame) -> Screen {
        let r = read(f, &Detect::default());
        println!("{}", r.describe());
        r.screen
    }

    /// 把清單區往上捲 dy（基準座標）
    fn scrolled(src: &Frame, dy: f64) -> Frame {
        let mut f = src.clone();
        let at = |v: f64| (v / REF_H * src.height as f64).round() as usize;
        let x1 = (1130.0 / REF_W * src.width as f64) as usize * 4;
        for y in at(130.0)..at(960.0 - dy) {
            let from = (y + at(dy)) * src.width * 4;
            f.bgra[y * src.width * 4..][..x1].copy_from_slice(&src.bgra[from..][..x1]);
        }
        f
    }

    #[test]
    fn real_screens_are_recognised() {
        assert_eq!(screen(&fixture("home.png")), Screen::Home);
        assert_eq!(screen(&fixture("dialog.png")), Screen::Dialog);
    }

    /// 用未縮小的原始截圖（或實機擷取）驗證：設定 REDEEM_SHOT_HOME / REDEEM_SHOT_DIALOG
    #[test]
    #[ignore]
    fn original_screenshots() {
        for (var, want) in [("REDEEM_SHOT_HOME", Screen::Home), ("REDEEM_SHOT_DIALOG", Screen::Dialog)] {
            assert_eq!(screen(&load(std::env::var(var).expect(var).as_ref())), want);
        }
    }

    /// 預設點擊的右下空白處，在兩個畫面都沒有文字或按鈕
    #[test]
    fn blank_click_point_is_empty_on_both_screens() {
        let p = crate::config::Points::default().blank;
        let (x, y) = (p.x * REF_W, p.y * REF_H);
        for (name, near) in [("home.png", 185.0..=230.0), ("dialog.png", 50.0..=80.0)] {
            let f = fixture(name);
            for px in f.pixels((x - 40.0, y - 40.0, x + 40.0, y + 40.0)) {
                assert!(near.contains(&luma(px)), "{name} 亮度 {}", luma(px));
            }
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
        let home = fixture("home.png");
        // 同一頁但清單捲動過（「>>」按鈕已不在原位，捲一列時原位變成「账号绑定」）
        for dy in [15.0, 30.0, 50.0, 70.0, 140.0, 224.0] {
            assert_eq!(screen(&scrolled(&home, dy)), Screen::Other, "捲動 {dy}");
        }
        // 同樣的底圖與頂部列，但清單是空的（其他設定分頁）
        let mut empty = home.clone();
        empty.fill((120.0, 160.0, 1130.0, 970.0), 212);
        assert_eq!(screen(&empty), Screen::Other);
        // 整頁都是「>>」
        let mut all = fake::home();
        all.fill((1058.0, ROW_HEADER - 21.0, 1101.0, ROW_HEADER + 21.0), 242);
        assert_eq!(screen(&all), Screen::Other);
        for v in [0, 60, 128, 215, 255] {
            assert_eq!(screen(&Frame::solid(1280, 720, v)), Screen::Other, "純色 {v}");
        }
    }

    #[test]
    fn dimmed_page_without_dialog_is_other() {
        // 半透明遮罩＋別的彈窗：變暗但沒有輸入框和按鍵圖示
        let mut f = fixture("dialog.png");
        f.fill((0.0, 363.0, REF_W, 761.0), 45);
        assert_eq!(screen(&f), Screen::Other);
    }

    #[test]
    fn typed_text_is_detected() {
        assert_eq!(typed_change(&fake::dialog(0), &fake::dialog(0)), 0.0);
        assert!(typed_change(&fake::dialog(0), &fake::dialog(4)) > 1.0);
        // 只有游標閃爍不算
        let mut caret = fake::dialog(0);
        caret.fill((690.0, 558.0, 692.0, 586.0), 230);
        assert!(typed_change(&fake::dialog(0), &caret) < Detect::default().typed_percent);
    }

    #[test]
    fn shrink_keeps_colour_order() {
        let f = Frame { width: 4, height: 2, bgra: [10, 20, 30, 255].repeat(8) };
        assert_eq!(f.shrink_rgb(2), (2, 1, [30, 20, 10].repeat(2)));
    }
}
