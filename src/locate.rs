//! 開始前的自動定位：在整個畫面裡找出「設定 → 其他」的 >> 方塊與「兌換獎勵」視窗，
//! 判斷版型、算出縮放與位移。只看形狀與亮度，不辨識文字，簡體繁體都一樣。
//!
//! 做法：先在縮小的畫面上掃過所有縮放與位置，再用原圖微調。

use crate::config::{Detect, Point, REF_H, REF_W};
use crate::layout::{Layout, Rect, Rows, View};
use crate::screen::{self, luma, Frame, Screen};

/// 介面縮放的搜尋範圍（相對於把截圖等比塞進畫面的大小）與粗搜間隔
const SCALES: (f64, f64) = (0.6, 1.6);
const SCALE_STEP: f64 = 1.02;

const DIALOG_ANCHOR: (f64, f64) = (1009.5, 572.0);

/// 亮度的累加表，任意矩形的平均都是固定時間
struct Lum {
    w: usize,
    h: usize,
    sum: Vec<u32>, // 允許溢位：相減後仍正確
}

impl Lum {
    /// 縮小 k 倍
    fn new(f: &Frame, k: usize) -> Self {
        let (w, h) = (f.width / k, f.height / k);
        let mut sum = vec![0u32; (w + 1) * (h + 1)];
        let mut line = vec![0f64; w];
        for y in 0..h {
            line.fill(0.0);
            for yy in y * k..(y + 1) * k {
                let row = &f.bgra[yy * f.width * 4..][..w * k * 4];
                for (x, block) in row.chunks_exact(4 * k).enumerate() {
                    line[x] += block.chunks_exact(4).map(luma).sum::<f64>();
                }
            }
            let mut acc = 0u32;
            for x in 0..w {
                acc = acc.wrapping_add((line[x] / (k * k) as f64).round() as u32);
                sum[(y + 1) * (w + 1) + x + 1] = sum[y * (w + 1) + x + 1].wrapping_add(acc);
            }
        }
        Self { w, h, sum }
    }

    /// 矩形的四個角，相對於基準點的索引位移，以及面積
    fn corners(&self, r: Rect) -> ([isize; 4], f64) {
        let round = |a: f64, b: f64| (a.round() as isize, (b.round() as isize).max(a.round() as isize + 1));
        let ((x0, x1), (y0, y1)) = (round(r.0, r.2), round(r.1, r.3));
        let w = self.w as isize + 1;
        ([y1 * w + x1, y0 * w + x0, y0 * w + x1, y1 * w + x0], ((x1 - x0) * (y1 - y0)) as f64)
    }

    fn mean_at(&self, base: isize, (c, area): &([isize; 4], f64)) -> f64 {
        let at = |i: usize| self.sum[(base + c[i]) as usize];
        at(0).wrapping_add(at(1)).wrapping_sub(at(2)).wrapping_sub(at(3)) as f64 / area
    }

    fn contains(&self, r: Rect) -> bool {
        r.0 >= 0.0 && r.1 >= 0.0 && r.2 <= self.w as f64 && r.3 <= self.h as f64
    }

    /// 平均亮度；邊界取到整數像素，至少一個像素
    fn mean(&self, r: Rect) -> f64 {
        let cut = |a: f64, b: f64, n: usize| {
            let a = (a.round().max(0.0) as usize).min(n - 1);
            (a, (b.round().max(0.0) as usize).clamp(a + 1, n))
        };
        let (x0, x1) = cut(r.0, r.2, self.w);
        let (y0, y1) = cut(r.1, r.3, self.h);
        let at = |x: usize, y: usize| self.sum[y * (self.w + 1) + x];
        let total = at(x1, y1).wrapping_sub(at(x0, y1)).wrapping_sub(at(x1, y0)).wrapping_add(at(x0, y0));
        total as f64 / ((x1 - x0) * (y1 - y0)) as f64
    }
}

/// 假設的縮放與基準點位置（像素）
#[derive(Clone, Copy, Debug)]
struct Fit {
    scale: f64,
    x: f64,
    y: f64,
}

struct Probe<'a> {
    lum: &'a Lum,
    fit: Fit,
    anchor: (f64, f64),
}

impl Probe<'_> {
    fn rect(&self, r: Rect) -> Rect {
        let x = |v: f64| self.fit.x + (v - self.anchor.0) * self.fit.scale;
        let y = |v: f64| self.fit.y + (v - self.anchor.1) * self.fit.scale;
        (x(r.0), y(r.1), x(r.2), y(r.3))
    }

    fn mean(&self, r: Rect) -> f64 {
        self.lum.mean(self.rect(r))
    }

    /// 方框四邊「內側 − 外側」的亮度差平均。邊界對準時最大
    fn edges(&self, r: Rect, sides: &[u8], max: f64) -> f64 {
        const T: f64 = 5.0;
        let sum: f64 = sides
            .iter()
            .map(|side| {
                let (inner, outer) = match side {
                    b'l' => ((r.0, r.1, r.0 + T, r.3), (r.0 - T, r.1, r.0, r.3)),
                    b'r' => ((r.2 - T, r.1, r.2, r.3), (r.2, r.1, r.2 + T, r.3)),
                    b't' => ((r.0, r.1, r.2, r.1 + T), (r.0, r.1 - T, r.2, r.1)),
                    _ => ((r.0, r.3 - T, r.2, r.3), (r.0, r.3, r.2, r.3 + T)),
                };
                (self.mean(inner) - self.mean(outer)).clamp(-max, max)
            })
            .sum();
        sum / sides.len() as f64
    }
}

/// 方塊中心比左邊底色亮多少
fn square_contrast(p: &Probe, dx: f64, y: f64) -> f64 {
    p.mean((1064.0 + dx, y - 16.0, 1095.0 + dx, y + 16.0)) - p.mean((1005.0 + dx, y - 16.0, 1045.0 + dx, y + 16.0))
}

/// 微調用的分數：每個方塊與四列開關的邊界
fn home_score(p: &Probe, rows: Rows) -> f64 {
    let dx = rows.dx();
    let squares: f64 = rows
        .buttons()
        .iter()
        .map(|&y| p.edges((1058.0 + dx, y - 21.5, 1101.0 + dx, y + 21.5), b"lrtb", 60.0))
        .sum();
    let switches: f64 = rows
        .switches()
        .iter()
        .map(|&y| {
            let l = (704.0 + dx, y - 27.0, 908.0 + dx, y + 27.0);
            let r = (908.0 + dx, y - 27.0, 1111.0 + dx, y + 27.0);
            // 深色在哪一邊取決於玩家的設定
            let dark = if p.mean(l) < p.mean(r) { l } else { r };
            -p.edges(dark, b"lrtb", 60.0)
        })
        .sum();
    squares + switches
}

/// 粗搜的門檻：每一列都有方塊、上面與標題列沒有、開關列對得上。
/// loose：手動校準時已經知道位置，對比低也接受
fn home_gate(p: &Probe, rows: Rows, loose: bool) -> bool {
    let (dx, min) = (rows.dx(), if loose { 2.5 } else { 7.0 });
    let mut weakest = f64::MAX;
    for &y in rows.buttons().iter().rev() {
        weakest = weakest.min(square_contrast(p, dx, y));
        if weakest < min {
            return false;
        }
    }
    // 兩列版型和「三列版型的其中兩列」只差在這裡
    if rows.gaps().iter().any(|&y| square_contrast(p, dx, y) > weakest * 0.5) {
        return false;
    }
    let ratio = |y: f64| {
        let a = p.mean((715.0 + dx, y - 18.0, 765.0 + dx, y + 18.0));
        let b = p.mean((1050.0 + dx, y - 18.0, 1100.0 + dx, y + 18.0));
        a.min(b) / a.max(b).max(1.0)
    };
    // 手動時其他條件較寬，多要求一列，才不會接受點錯的列
    let (max, need) = if loose { (0.92, screen::SWITCHES_MIN + 1) } else { (0.85, screen::SWITCHES_MIN) };
    rows.switches().iter().filter(|&&y| ratio(y) < max).count() >= need
}

const INPUT: Rect = (678.0, 547.0, 1341.0, 597.0);
/// 鍵帽的寬度會隨字型略有不同，所以只用中間一段的上下緣
const CAPS: [Rect; 2] = [(882.0, 723.0, 902.0, 752.5), (1018.0, 723.0, 1062.0, 752.5)];

fn dialog_score(p: &Probe) -> f64 {
    let input = p.edges(INPUT, b"lrtb", 40.0);
    let caps: f64 = CAPS.iter().map(|&c| p.edges(c, b"tb", 80.0)).sum();
    // 按鍵列比上下都暗
    let strip = -p.edges((1200.0, 712.0, 1500.0, 761.0), b"tb", 20.0);
    input * 3.0 + caps * 0.5 + strip
}

fn dialog_gate(p: &Probe, loose: bool) -> bool {
    let k = if loose { 0.4 } else { 1.0 };
    let strip = p.mean((1200.0, 722.0, 1500.0, 750.0));
    // 鍵帽上緣沒有字的一條
    if p.mean((875.0, 726.0, 908.0, 731.0)) - strip < 40.0 * k || p.mean((1010.0, 726.0, 1068.0, 731.0)) - strip < 40.0 * k {
        return false;
    }
    let box_ = p.mean((930.0, 553.0, 1325.0, 591.0));
    let around = [(1355.0, 553.0, 1500.0, 591.0), (930.0, 515.0, 1325.0, 538.0), (930.0, 606.0, 1325.0, 640.0)];
    around.iter().all(|&r| box_ - p.mean(r) >= 6.0 * k)
}

/// 要找的畫面
#[derive(Clone, Copy)]
enum Target {
    Home(Rows),
    Dialog,
}

impl Target {
    /// 比對的基準點，微調時只有縮放會影響其他位置
    fn anchor(self) -> (f64, f64) {
        match self {
            Target::Home(r) => (1079.5 + r.dx(), r.entry_y()),
            Target::Dialog => DIALOG_ANCHOR,
        }
    }

    /// 必須完整落在畫面內的範圍
    fn bounds(self) -> Rect {
        match self {
            Target::Home(r) => (690.0, 100.0, 1150.0, r.switches()[3] + 33.0),
            Target::Dialog => (600.0, 363.0, 1510.0, 765.0),
        }
    }

    /// 最先檢查的一組：(亮的地方, 旁邊, 至少亮多少)。大部分位置在這裡就能排除
    fn quick(self, loose: bool) -> (Rect, Rect, f64) {
        let k = if loose { 0.4 } else { 1.0 };
        match self {
            Target::Home(r) => {
                let (dx, y) = (r.dx(), r.entry_y());
                ((1064.0 + dx, y - 16.0, 1095.0 + dx, y + 16.0), (1005.0 + dx, y - 16.0, 1045.0 + dx, y + 16.0), 4.0 * k)
            }
            Target::Dialog => ((875.0, 726.0, 908.0, 731.0), (1200.0, 722.0, 1500.0, 750.0), 25.0 * k),
        }
    }

    fn gate(self, p: &Probe, loose: bool) -> bool {
        match self {
            Target::Home(r) => home_gate(p, r, loose),
            Target::Dialog => dialog_gate(p, loose),
        }
    }

    fn score(self, p: &Probe) -> f64 {
        match self {
            Target::Home(r) => home_score(p, r),
            Target::Dialog => dialog_score(p),
        }
    }
}

/// 使用者點的位置（像素），對應到基準座標的哪個範圍
pub struct Hint {
    pub at: (f64, f64),
    pub within: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Miss {
    NotFound,
    /// 不只一處符合
    Ambiguous,
}

impl Miss {
    pub fn reason(self) -> &'static str {
        match self {
            Miss::NotFound => "找不到符合的位置",
            Miss::Ambiguous => "有好幾處看起來都像，無法確定",
        }
    }
}

/// 一張畫面的累加表：縮小的用來粗搜，原尺寸的用來微調
struct Scan {
    unit: f64,
    k: usize,
    small: Lum,
    full: Lum,
}

impl Scan {
    fn new(f: &Frame) -> Result<Self, Miss> {
        let unit = (f.width as f64 / REF_W).min(f.height as f64 / REF_H);
        if unit < 0.2 {
            return Err(Miss::NotFound);
        }
        let k = ((unit / 0.3) as usize).max(1);
        Ok(Self { unit, k, small: Lum::new(f, k), full: Lum::new(f, 1) })
    }
}

/// 所有符合的位置與分數，像的在前面。每一群只留一個
fn search(scan: &Scan, t: Target, hints: &[Hint]) -> Vec<(f64, Fit)> {
    let Scan { unit, k, small, full } = scan;
    let loose = !hints.is_empty();
    let kf = *k as f64;
    let (anchor, b) = (t.anchor(), t.bounds());

    // 粗搜：每個縮放、每個位置
    let mut found: Vec<(f64, Fit)> = Vec::new();
    let mut rel = SCALES.0;
    while rel <= SCALES.1 {
        let scale = unit * rel / kf;
        rel *= SCALE_STEP;
        // 基準點可以在的範圍
        let mut x = ((anchor.0 - b.0) * scale, small.w as f64 - (b.2 - anchor.0) * scale);
        let mut y = ((anchor.1 - b.1) * scale, small.h as f64 - (b.3 - anchor.1) * scale);
        for h in hints {
            let (hx, hy) = (h.at.0 / kf, h.at.1 / kf);
            x = (x.0.max(hx - (h.within.2 - anchor.0) * scale), x.1.min(hx - (h.within.0 - anchor.0) * scale));
            y = (y.0.max(hy - (h.within.3 - anchor.1) * scale), y.1.min(hy - (h.within.1 - anchor.1) * scale));
        }
        let origin = Probe { lum: small, fit: Fit { scale, x: 0.0, y: 0.0 }, anchor };
        let (bright, side, min) = t.quick(loose);
        let (bright, side) = (small.corners(origin.rect(bright)), small.corners(origin.rect(side)));
        // 位置取整數像素，並留一格避免超出邊界
        let (x, y) = ((x.0.ceil() + 1.0, x.1 - 1.0), (y.0.ceil() + 1.0, y.1 - 1.0));
        let mut py = y.0;
        while py <= y.1 {
            let mut px = x.0;
            while px <= x.1 {
                let base = py as isize * (small.w as isize + 1) + px as isize;
                if small.mean_at(base, &bright) - small.mean_at(base, &side) < min {
                    px += 1.0;
                    continue;
                }
                let p = Probe { lum: small, fit: Fit { scale, x: px, y: py }, anchor };
                if t.gate(&p, loose) {
                    found.push((t.score(&p), p.fit));
                }
                px += 1.0;
            }
            py += 1.0;
        }
    }

    // 每一群只留分數最高的
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut tops: Vec<(f64, Fit)> = Vec::new();
    for (s, c) in found {
        let same = |o: &(f64, Fit)| {
            (o.1.x - c.x).hypot(o.1.y - c.y) < 40.0 * o.1.scale && (o.1.scale / c.scale).ln().abs() < 0.12
        };
        if !tops.iter().any(same) {
            tops.push((s, c));
            if tops.len() >= 4 {
                break;
            }
        }
    }
    let refine = |c: Fit| {
        let mut best = Fit { scale: c.scale * kf, x: c.x * kf, y: c.y * kf };
        let score = |fit: Fit| t.score(&Probe { lum: full, fit, anchor });
        let mut top = score(best);
        let (mut ds, mut dp) = (0.012, (kf / 2.0).max(1.0));
        while ds > 0.0005 {
            let mut moved = false;
            let from = best;
            for a in -1..=1 {
                for b in -1..=1 {
                    for c in -1..=1 {
                        let next = Fit {
                            scale: from.scale * (1.0 + a as f64 * ds),
                            x: from.x + b as f64 * dp,
                            y: from.y + c as f64 * dp,
                        };
                        let s = score(next);
                        if s > top + 1e-9 {
                            (top, best, moved) = (s, next, true);
                        }
                    }
                }
            }
            if !moved {
                ds /= 2.0;
                dp = (dp / 2.0).max(0.25);
            }
        }
        (top, best)
    };
    let mut out: Vec<(f64, Fit)> = tops
        .into_iter()
        .map(|(_, c)| refine(c))
        .filter(|&(_, fit)| {
            let p = Probe { lum: full, fit, anchor };
            t.gate(&p, loose) && full.contains(p.rect(b))
        })
        .collect();
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    // 微調後常會收斂到同一處
    let mut kept: Vec<(f64, Fit)> = Vec::new();
    for o in out {
        if kept.iter().all(|k| (k.1.x - o.1.x).hypot(k.1.y - o.1.y) >= 40.0 * k.1.scale) {
            kept.push(o);
        }
    }
    kept
}

/// 去掉明顯比較不像的
fn strongest<T>(mut items: Vec<(f64, T)>) -> impl Iterator<Item = T> {
    let limit = items.iter().map(|i| i.0).fold(0.0, f64::max) * 0.6;
    items.retain(|i| i.0 >= limit);
    items.into_iter().map(|i| i.1)
}

/// 只能剛好有一個
fn only<T>(items: impl IntoIterator<Item = T>) -> Result<T, Miss> {
    let mut items = items.into_iter();
    match (items.next(), items.next()) {
        (Some(x), None) => Ok(x),
        (None, _) => Err(Miss::NotFound),
        _ => Err(Miss::Ambiguous),
    }
}

fn view(fit: Fit, anchor: (f64, f64), f: &Frame) -> View {
    View::from_pixels(fit.scale, fit.x - anchor.0 * fit.scale, fit.y - anchor.1 * fit.scale, f.size())
}

/// 頂部深色列的下緣要在預期的位置。清單捲動時方塊會移動，這條線不會
fn header_matches(f: &Frame, v: &View) -> bool {
    let rows = |a: f64, b: f64| {
        let r = v.rect((1330.0, a, 1560.0, b));
        let (mut s, mut n) = (0.0, 0);
        for p in f.pixels(r) {
            s += luma(p);
            n += 1;
        }
        s / n.max(1) as f64
    };
    let (dark, bright) = (rows(60.0, 90.0), rows(135.0, 150.0));
    let at = |v: f64| (v - dark) / (bright - dark);
    bright - dark > 80.0 && at(rows(95.0, 101.0)) < 0.3 && at(rows(115.0, 121.0)) > 0.9
}

/// 找到的畫面一。對話框還沒打開，先假設用同一組換算
fn home_layout(rows: Rows, home: View) -> Layout {
    Layout::new(rows, home, home)
}

/// 自動找畫面一。嚴格：每種版型都試，方塊、標題、開關列、頂部列、「兌換碼」的文字寬度都要符合，
/// 而且只有一種版型、一個位置符合
pub fn find_home(f: &Frame, d: &Detect) -> Result<Layout, Miss> {
    let scan = Scan::new(f)?;
    only(Rows::ALL.into_iter().flat_map(|rows| {
        let t = Target::Home(rows);
        search(&scan, t, &[]).into_iter().map(move |(_, fit)| home_layout(rows, view(fit, t.anchor(), f)))
    }).filter(|l| {
        let r = screen::read(f, d, l);
        r.screen == Screen::Home && r.buttons.iter().all(|&b| b >= d.button_contrast) && header_matches(f, &l.home)
    }))
}

/// 自動找畫面二。home 是已經找到的畫面一
pub fn find_dialog(f: &Frame, d: &Detect, home: &Layout) -> Result<Layout, Miss> {
    let layouts = strongest(search(&Scan::new(f)?, Target::Dialog, &[])).map(|fit| {
        let v = view(fit, DIALOG_ANCHOR, f);
        Layout { check_label: home.check_label, ..Layout::new(home.rows, home.home, v) }
    });
    only(layouts.filter(|l| plausible(&l.home, &l.dialog) && screen::read(f, d, l).screen == Screen::Dialog))
}

/// 兩個畫面的縮放應該差不多
fn plausible(home: &View, dialog: &View) -> bool {
    (0.7..=1.4).contains(&(dialog.scale_x / home.scale_x))
}

/// 還沒定位時，判斷大概是哪個畫面（只用來顯示說明）
pub fn identify(f: &Frame, d: &Detect) -> Option<(Screen, Layout)> {
    if let Ok(l) = find_home(f, d) {
        return Some((Screen::Home, l));
    }
    let guess = home_layout(Rows::Three, View::guess(f.size()));
    find_dialog(f, d, &guess).ok().map(|l| (Screen::Dialog, l))
}

fn pixel(f: &Frame, p: Point) -> (f64, f64) {
    (p.x * f.width as f64, p.y * f.height as f64)
}

/// 手動：使用者點了「兌換碼」的 >>
pub fn find_home_at(f: &Frame, entry: Point) -> Result<(Rows, View), Miss> {
    let scan = Scan::new(f)?;
    let found = Rows::ALL.into_iter().flat_map(|rows| {
        let t = Target::Home(rows);
        let (x, y) = t.anchor();
        let hint = Hint { at: pixel(f, entry), within: (x - 27.0, y - 27.0, x + 27.0, y + 27.0) };
        search(&scan, t, &[hint]).into_iter().map(move |(s, fit)| (s, (rows, view(fit, (x, y), f))))
    });
    only(strongest(found.collect()))
}

/// 手動：使用者點了輸入框（以及「确认」）
pub fn find_dialog_at(f: &Frame, home: &View, input: Point, confirm: Option<Point>) -> Result<View, Miss> {
    let mut hints = vec![Hint { at: pixel(f, input), within: (670.0, 540.0, 1349.0, 604.0) }];
    hints.extend(confirm.map(|c| Hint { at: pixel(f, c), within: CONFIRM }));
    let found = search(&Scan::new(f)?, Target::Dialog, &hints);
    only(strongest(found).map(|fit| view(fit, DIALOG_ANCHOR, f)).filter(|v| plausible(home, v)))
}

/// 「确认」按鈕（鍵帽加文字）的範圍
pub const CONFIRM: Rect = (985.0, 706.0, 1155.0, 768.0);

/// 兩張畫面上都沒有文字或按鈕的空白處
pub fn pick_blank(home: &Frame, dialog: &Frame, l: &Layout) -> Option<Point> {
    let calm = |f: &Frame, p: Point, range: f64| {
        let (rx, ry) = (28.0 / REF_W * l.home.scale_x, 28.0 / REF_H * l.home.scale_y);
        let (lo, hi) = f
            .pixels((p.x - rx, p.y - ry, p.x + rx, p.y + ry))
            .fold((255.0f64, 0.0f64), |(lo, hi), px| (lo.min(luma(px)), hi.max(luma(px))));
        hi - lo <= range
    };
    l.blank_candidates().into_iter().find(|&p| l.blank_ok(p) && calm(home, p, 70.0) && calm(dialog, p, 50.0))
}

/// 手動校準時，兩個畫面都已知，若預設門檻認不出來（HDR、濾鏡），就改用量到的數值。
/// 差異太小、不可靠時回傳 None
pub fn thresholds(home: &Frame, dialog: &Frame, l: &Layout, d: &Detect) -> Option<Detect> {
    let ok = |d: &Detect| {
        screen::read(home, d, l).screen == Screen::Home && screen::read(dialog, d, l).screen == Screen::Dialog
    };
    if ok(d) {
        return Some(d.clone());
    }
    let (h, g) = (screen::read(home, d, l), screen::read(dialog, d, l));
    let mut toggles = h.toggles;
    toggles.sort_by(f64::total_cmp);
    // 停用的開關沒有深淺差，只看必須認出的那幾列
    let toggle = toggles[screen::SWITCHES_MIN - 1];
    let button = h.buttons.iter().copied().fold(f64::MAX, f64::min);
    let gap_button = h.gaps.iter().copied().fold(0.0, f64::max);
    let gap = h.blank - g.blank;
    if gap < 30.0 || button < 5.0 || button < gap_button * 1.5 || toggle > 0.9 || g.input < 5.0 || g.esc.min(g.space) < 20.0 {
        return None;
    }
    let new = Detect {
        blank_bright_min: g.blank + gap * 0.6,
        blank_dark_max: g.blank + gap * 0.4,
        bar_dark_max: d.bar_dark_max.max(h.bar.max(g.bar) + 15.0),
        button_contrast: d.button_contrast.min(button * 0.6),
        toggle_ratio_max: d.toggle_ratio_max.max((toggle + 1.0) / 2.0),
        input_contrast: d.input_contrast.min(g.input * 0.5),
        keycap_contrast: d.keycap_contrast.min(g.esc.min(g.space) * 0.5),
        typed_percent: d.typed_percent,
    };
    ok(&new).then_some(new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{self, arrange, arrange_rows, compose_dialog, compose_home, fixture, load, noisy, overlaid, scrolled};

    /// (名稱, 大小, 介面縮放)
    const CASES: &[(&str, (usize, usize), f64)] = &[
        ("1080p", (1920, 1080), 1.0),
        ("1440p", (2560, 1440), 1.0),
        ("4K", (3840, 2160), 1.0),
        ("16:10", (1920, 1200), 1.0),
        ("21:9", (3440, 1440), 1.0),
        ("21:9 介面大", (3440, 1440), 1.15),
        ("有邊框視窗", (1584, 861), 1.0),
        ("小視窗", (1280, 720), 1.0),
        ("介面 0.85", (1920, 1080), 0.85),
        ("介面 1.15", (1920, 1080), 1.15),
        ("16:10 介面 0.85", (1920, 1200), 0.85),
    ];

    /// 找到的位置與實際位置的差，單位是基準座標
    fn error(size: (usize, usize), want: &View, got: &View, points: &[(f64, f64)]) -> f64 {
        let k = want.pixel_scale(size.0);
        points
            .iter()
            .map(|&(x, y)| {
                let (a, b) = (want.point(x, y), got.point(x, y));
                ((a.x - b.x) * size.0 as f64).hypot((a.y - b.y) * size.1 as f64) / k
            })
            .fold(0.0, f64::max)
    }

    /// 找出兩個畫面，並確認版型正確、誤差遠小於按鈕、換算後認得出來
    fn check(name: &str, size: (usize, usize), truth: &Layout, home: &Frame, dialog: &Frame) {
        let d = Detect::default();
        let name = format!("{name} {}", truth.rows.label());
        let h = find_home(home, &d).unwrap_or_else(|e| panic!("{name} 畫面一 {e:?}"));
        assert_eq!(h.rows, truth.rows, "{name}");
        let mut l = find_dialog(dialog, &d, &h).unwrap_or_else(|e| panic!("{name} 對話框 {e:?}"));
        let eh = error(size, &truth.home, &l.home, &[(1079.0, 273.0), (1079.0, 343.0), (704.0, 787.0)]);
        let eg = error(size, &truth.dialog, &l.dialog, &[(678.0, 547.0), (1341.0, 597.0), (1067.0, 737.0)]);
        println!("{name} {}x{}：誤差 {eh:.2} / {eg:.2}", size.0, size.1);
        // 方塊半邊 21、確認鈕半高 15
        assert!(eh < 5.0 && eg < 4.0, "{name} 誤差 {eh:.2} / {eg:.2}");
        l.points.blank = pick_blank(home, dialog, &l).unwrap_or_else(|| panic!("{name} 找不到空白處"));
        l.check_blank().unwrap();
        assert!(truth.blank_ok(l.points.blank), "{name} 空白處不安全");
        assert_eq!(screen::read(home, &d, &l).screen, Screen::Home, "{name}");
        assert_eq!(screen::read(dialog, &d, &l).screen, Screen::Dialog, "{name}");
        // 沒有兩邊互相誤認
        assert!(find_home(dialog, &d).is_err() && find_dialog(home, &d, &h).is_err(), "{name}");
    }

    /// 兩種版型 × 每種大小，加上覆蓋層
    fn check_composed(three: &Frame, two: &Frame, dialog: &Frame) {
        std::thread::scope(|s| {
            for &(name, size, ui) in CASES {
                s.spawn(move || {
                    for (rows, src) in [(Rows::Three, three), (Rows::Two, two)] {
                        let l = arrange_rows(rows, size, ui);
                        let (h, g) = (compose_home(src, size, &l), compose_dialog(src, dialog, size, &l));
                        check(name, size, &l, &h, &g);
                        check(&format!("{name}＋覆蓋層"), size, &l, &overlaid(&h, &l.home), &overlaid(&g, &l.home));
                        for n in 1..=4 - screen::SWITCHES_MIN {
                            let h = fake::disabled(&h, &l, n);
                            check(&format!("{name}＋停用 {n} 列"), size, &l, &h, &g);
                        }
                    }
                });
            }
        });
    }

    /// 16:10 兩列版型沒有真實截圖，這裡是由 16:9 截圖合成的；所有對話框在 16:9 以外也都是合成的
    #[test]
    fn composed_from_fixtures() {
        check_composed(&fixture("home.png"), &fixture("home-two-rows.png"), &fixture("dialog.png"));
    }

    #[test]
    fn drawn_screens() {
        for &(name, size, ui) in CASES {
            for rows in Rows::ALL {
                let l = arrange_rows(rows, size, ui);
                check(name, size, &l, &fake::home_in(size, &l), &fake::dialog_in(size, &l, 0));
            }
        }
    }

    /// 畫面一位置與對話框大小各自不同
    #[test]
    fn screens_have_independent_views() {
        let size = (2560, 1440);
        let home = View::from_pixels(1.28, 90.0, 0.0, size);
        let dialog = View::from_pixels(1.12, 160.0, 60.0, size);
        let l = Layout::new(Rows::Three, home, dialog);
        check("各自換算", size, &l, &fake::home_in(size, &l), &fake::dialog_in(size, &l, 0));
    }

    /// 三台電腦的真實畫面：版型與「兌換碼」的位置
    #[test]
    fn real_screens() {
        for (name, h, rows, x, y) in [
            ("home.png", 1125.0, Rows::Three, 1079.5, 343.0),
            ("home-16x10.png", 1249.0, Rows::Three, 1081.0, 343.0),
            ("home-two-rows.png", 1125.0, Rows::Two, 1074.0, 273.0),
        ] {
            let l = find_home(&fixture(name), &Detect::default()).unwrap();
            let p = l.points.entry;
            println!("{name} {} >> ({:.1}, {:.1})", l.rows.label(), p.x * 2000.0, p.y * h);
            assert_eq!(l.rows, rows);
            assert!((p.x * 2000.0 - x).abs() < 4.0 && (p.y * h - y).abs() < 4.0);
        }
    }

    /// 量一次定位要多久：cargo test --release scan_speed -- --ignored --nocapture
    #[test]
    #[ignore]
    fn scan_speed() {
        let d = Detect::default();
        for size in [(1920, 1080), (2560, 1440), (3840, 2160), (3440, 1440)] {
            let l = arrange(size, 1.0);
            let (h, g) = (compose_home(&fixture("home.png"), size, &l), compose_dialog(&fixture("home.png"), &fixture("dialog.png"), size, &l));
            let t = std::time::Instant::now();
            let found = find_home(&h, &d).unwrap();
            let a = t.elapsed();
            find_dialog(&g, &d, &found).unwrap();
            println!("{size:?}：畫面一 {a:?}、對話框 {:?}", t.elapsed() - a);
        }
    }

    /// 用全尺寸原圖驗證：REDEEM_SHOT_HOME / _DIALOG / _HOME_16X10 / _HOME_TWO
    #[test]
    #[ignore]
    fn original_composed() {
        let get = |v: &str| load(std::env::var(v).expect(v).as_ref());
        let (home, two) = (get("REDEEM_SHOT_HOME"), get("REDEEM_SHOT_HOME_TWO"));
        let (tall, dialog) = (get("REDEEM_SHOT_HOME_16X10"), get("REDEEM_SHOT_DIALOG"));
        check_composed(&home, &two, &dialog);
        for (name, real, rows) in [("真實 16:9", &home, Rows::Three), ("真實 16:9", &two, Rows::Two), ("真實 16:10", &tall, Rows::Three)] {
            let size = real.size();
            let l = arrange_rows(rows, size, 1.0);
            check(name, size, &l, real, &compose_dialog(&home, &dialog, size, &l));
            for dy in [10.0, 15.0, 35.0, 70.0, 105.0, 140.0, 210.0] {
                assert!(find_home(&scrolled(real, dy), &Detect::default()).is_err(), "{name} 捲動 {dy}");
            }
        }
    }

    #[test]
    fn rejects_everything_else() {
        let d = Detect::default();
        let miss = |f: &Frame, why: &str| assert!(find_home(f, &d).is_err(), "誤認：{why}");
        for name in ["home.png", "home-16x10.png", "home-two-rows.png"] {
            let real = fixture(name);
            // 捲動：半列、一列（三列版型會很像兩列版型）、兩列
            for dy in [8.0, 12.0, 20.0, 35.0, 50.0, 66.0, 70.0, 74.0, 105.0, 140.0, 210.0, 224.0, 400.0] {
                miss(&scrolled(&real, dy), &format!("{name} 捲動 {dy}"));
            }
            // 前幾列開關停用時，捲動過的一樣不能誤認
            let l = find_home(&real, &d).unwrap();
            for n in 1..=4 - screen::SWITCHES_MIN {
                let off = fake::disabled(&real, &l, n);
                for dy in [8.0, 12.0, 20.0, 35.0, 50.0, 66.0, 70.0, 74.0, 105.0, 140.0, 210.0, 224.0, 400.0] {
                    miss(&scrolled(&off, dy), &format!("{name} 停用 {n} 列、捲動 {dy}"));
                }
            }
        }
        // 缺一個方塊
        for y in [273.0, 343.0, 413.0] {
            let mut f = fixture("home.png");
            f.fill((1045.0, y - 28.0, 1108.0, y + 28.0), 214);
            miss(&f, &format!("缺方塊 {y}"));
        }
        // 上面多一個、下面多一個（四列）
        for y in [203.0, 483.0] {
            let mut f = fake::home();
            f.fill((1058.0, y - 21.0, 1101.0, y + 21.0), 242);
            miss(&f, &format!("多方塊 {y}"));
        }
        // 倒數第二列是四個字，不是「兌換碼」
        for (rows, y) in [(Rows::Three, 343.0), (Rows::Two, 273.0)] {
            let l = arrange_rows(rows, fake::SMALL, 1.0);
            let mut f = fake::home_in(fake::SMALL, &l);
            f.fill((224.0, y - 10.0, 246.0, y + 10.0), 80);
            miss(&f, &format!("{} 文字不符", rows.label()));
        }
        // 只有雜訊、亮點、純色
        miss(&noisy(&Frame::solid(1000, 562, 200), 55), "雜訊");
        let mut spots = Frame::solid(1000, 562, 90);
        for i in 0..60 {
            let (x, y) = ((i * 337 % 1900) as f64, (i * 211 % 1050) as f64);
            spots.fill((x, y, x + 43.0, y + 43.0), 245);
        }
        miss(&spots, "亮方塊");
        for v in [0, 128, 255] {
            miss(&Frame::solid(1920, 1080, v), "純色");
        }
        miss(&fixture("dialog.png"), "對話框");
        // 變暗但不是兌換視窗
        let mut f = fixture("dialog.png");
        f.fill((0.0, 363.0, 2000.0, 761.0), 45);
        assert!(find_dialog(&f, &d, &fake::plain()).is_err());
        // 兩份一樣的設定清單
        let two = fake::home_in((2000, 1125), &arrange((2000, 1125), 1.0));
        let mut wide = Frame::solid(4000, 1125, 0);
        for y in 0..1125 {
            for part in 0..2 {
                wide.bgra[(y * 4000 + part * 2000) * 4..][..8000].copy_from_slice(&two.bgra[y * 8000..][..8000]);
            }
        }
        assert_eq!(find_home(&wide, &d).err(), Some(Miss::Ambiguous));
    }

    #[test]
    fn tolerates_noise_on_real_screen() {
        let size = (1920, 1200);
        let l = arrange(size, 1.0);
        let (h, g) = (fixture("home.png"), fixture("dialog.png"));
        check("雜訊", size, &l, &noisy(&compose_home(&h, size, &l), 6), &noisy(&compose_dialog(&h, &g, size, &l), 4));
    }

    /// 對比被壓低（濾鏡、HDR）時自動會放棄；有使用者點的位置就能找到，並換成量到的門檻
    #[test]
    fn hints_find_low_contrast_screens() {
        let (size, g, d) = ((1920, 1200), fixture("dialog.png"), Detect::default());
        for (rows, name) in [(Rows::Three, "home.png"), (Rows::Two, "home-two-rows.png")] {
            let l = arrange_rows(rows, size, 1.0);
            let h = fixture(name);
            let home = fake::disabled(&compose_home(&h, size, &l), &l, 2).map(|c| 90.0 + c * 0.35);
            let dialog = compose_dialog(&h, &g, size, &l).map(|c| 70.0 + c * 0.42);
            assert!(find_home(&home, &d).is_err());
            let click = |y: f64| l.home.point(1085.0 + rows.dx(), y + 6.0);
            let (got, hv) = find_home_at(&home, click(rows.entry_y())).unwrap();
            assert_eq!(got, rows);
            // 點到同一組的其他列（用戶中心、帳號綁定）不會被接受
            for &y in rows.buttons().iter().filter(|&&y| y != rows.entry_y()) {
                assert!(find_home_at(&home, click(y)).is_err(), "{name} {y}");
            }
            assert!(find_home_at(&home, l.home.point(1600.0, 600.0)).is_err());
            let (input, confirm) = (l.dialog.point(800.0, 580.0), l.dialog.point(1110.0, 742.0));
            for c in [None, Some(confirm)] {
                let dv = find_dialog_at(&dialog, &hv, input, c).unwrap();
                assert!(error(size, &l.home, &hv, &[(1079.0, 343.0), (704.0, 787.0)]) < 5.0);
                assert!(error(size, &l.dialog, &dv, &[(678.0, 547.0), (1067.0, 737.0)]) < 5.0);
                let new = thresholds(&home, &dialog, &Layout::new(rows, hv, dv), &d).expect("門檻");
                assert_ne!(new, d);
            }
            assert!(find_dialog_at(&dialog, &hv, l.dialog.point(300.0, 200.0), None).is_err());
            // 分不出來就不給門檻
            let flat = home.map(|c| 128.0 + (c - 128.0) * 0.1);
            assert!(thresholds(&flat, &flat, &l, &d).is_none());
        }
    }
}
