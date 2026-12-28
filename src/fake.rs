//! 測試用的假畫面：程式畫的，以及用截圖縮圖合成的各種解析度與比例。

use std::path::Path;

use crate::config::{REF_H, REF_W};
use crate::layout::{Layout, Rect, Rows, View};
use crate::screen::Frame;

impl Frame {
    pub fn solid(w: usize, h: usize, v: u8) -> Self {
        Self { width: w, height: h, bgra: [v, v, v, 255].repeat(w * h) }
    }

    /// 以基準座標填色，v 是這個畫面的換算
    pub fn fill_at(&mut self, v: &View, r: Rect, c: u8) {
        let r = v.rect(r);
        let at = |v: f64, n: usize| ((v * n as f64).round().max(0.0) as usize).min(n);
        let (x0, x1) = (at(r.0, self.width), at(r.2, self.width));
        for y in at(r.1, self.height)..at(r.3, self.height) {
            for x in x0..x1 {
                self.bgra[(y * self.width + x) * 4..][..3].fill(c);
            }
        }
    }

    pub fn fill(&mut self, r: Rect, c: u8) {
        self.fill_at(&View::IDENTITY, r, c);
    }

    pub fn map(&self, f: impl Fn(f64) -> f64) -> Self {
        let mut out = self.clone();
        for p in out.bgra.chunks_exact_mut(4) {
            for c in &mut p[..3] {
                *c = f(*c as f64).clamp(0.0, 255.0) as u8;
            }
        }
        out
    }

    fn sample(&self, x: f64, y: f64) -> [f64; 3] {
        let (x, y) = (x.clamp(0.0, self.width as f64 - 1.001), y.clamp(0.0, self.height as f64 - 1.001));
        let (i, j) = (x as usize, y as usize);
        let (fx, fy) = (x - i as f64, y - j as f64);
        std::array::from_fn(|c| {
            let at = |dx: usize, dy: usize| self.bgra[((j + dy) * self.width + i + dx) * 4 + c] as f64;
            (at(0, 0) * (1.0 - fx) + at(1, 0) * fx) * (1.0 - fy) + (at(0, 1) * (1.0 - fx) + at(1, 1) * fx) * fy
        })
    }
}

pub const SMALL: (usize, usize) = (1000, 562);
const EVERYWHERE: (f64, f64) = (-9000.0, 9000.0);

pub fn plain() -> Layout {
    Layout::new(Rows::Three, View::IDENTITY, View::IDENTITY)
}

/// 任意大小與介面縮放：畫面一靠左上，對話框置中
pub fn arrange(size: (usize, usize), ui: f64) -> Layout {
    arrange_rows(Rows::Three, size, ui)
}

pub fn arrange_rows(rows: Rows, size: (usize, usize), ui: f64) -> Layout {
    let (w, h) = (size.0 as f64, size.1 as f64);
    let s = (w / REF_W).min(h / REF_H) * ui;
    Layout::new(
        rows,
        View::from_pixels(s, 0.0, 0.0, size),
        View::from_pixels(s, (w - s * REF_W) / 2.0, (h - s * REF_H) / 2.0, size),
    )
}

pub fn home_in(size: (usize, usize), l: &Layout) -> Frame {
    let (v, (x0, x1)) = (&l.home, EVERYWHERE);
    let mut f = Frame::solid(size.0, size.1, 215);
    f.fill_at(v, (x0, 0.0, x1, 108.0), 29);
    let dx = l.rows.dx();
    let mut fill = |r: Rect, c: u8| f.fill_at(v, (r.0 + dx, r.1, r.2 + dx, r.3), c);
    let mut square = |y: f64| {
        fill((1054.0, y - 26.0, 1105.0, y + 26.0), 165);
        fill((1058.0, y - 21.0, 1101.0, y + 21.0), 242);
    };
    l.rows.buttons().iter().for_each(|&y| square(y));
    square(l.rows.switches()[3] + 140.0);
    for (i, on) in [false, false, true, false, true].into_iter().enumerate() {
        let y = l.rows.switches()[0] + 70.0 * i as f64;
        fill((704.0, y - 27.0, 1111.0, y + 27.0), 209);
        let x = if on { 908.0 } else { 704.0 };
        fill((x, y - 27.0, x + 204.0, y + 27.0), 112);
    }
    // 標題線與每一列的文字：「兌換碼」三個字，其他四個字
    for y in [224.0, l.rows.header_y() + 30.0] {
        f.fill_at(v, (130.0, y - 1.5, 1111.0, y + 1.5), 170);
    }
    for &y in l.rows.buttons() {
        for i in 0..if y == l.rows.entry_y() { 3 } else { 4 } {
            let x = 146.0 + i as f64 * 26.0;
            f.fill_at(v, (x, y - 10.0, x + 22.0, y + 10.0), 80);
        }
    }
    f
}

pub fn dialog_in(size: (usize, usize), l: &Layout, text_len: usize) -> Frame {
    let (v, (x0, x1)) = (&l.dialog, EVERYWHERE);
    let mut f = home_in(size, l).map(|c| c * 0.29);
    f.fill_at(v, (x0, 363.0, x1, 712.0), 51);
    f.fill_at(v, (x0, 712.0, x1, 761.0), 37);
    f.fill_at(v, (678.0, 547.0, 1341.0, 597.0), 74);
    f.fill_at(v, (867.0, 723.0, 915.0, 752.0), 165);
    f.fill_at(v, (1002.0, 723.0, 1077.0, 752.0), 165);
    for i in 0..text_len {
        let x = 690.0 + i as f64 * 16.0;
        f.fill_at(v, (x, 560.0, x + 8.0, 584.0), 230);
    }
    f
}

pub fn home() -> Frame {
    home_in(SMALL, &plain())
}

pub fn dialog(text_len: usize) -> Frame {
    dialog_in(SMALL, &plain(), text_len)
}

/// 由使用者截圖縮小、塗掉個人資訊後的版本
pub fn fixture(name: &str) -> Frame {
    load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name))
}

pub fn load(p: &Path) -> Frame {
    let img = image::open(p).unwrap().to_rgba8();
    let (width, height) = (img.width() as usize, img.height() as usize);
    let mut bgra = img.into_raw();
    bgra.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    Frame { width, height, bgra }
}

/// 把 16:9 的截圖依 l 重新擺放成另一種大小。超出截圖的部分延伸邊緣
pub fn compose_home(src: &Frame, size: (usize, usize), l: &Layout) -> Frame {
    compose(size, |x, y| {
        let (rx, ry) = l.home.invert(crate::config::Point { x, y });
        at_ref(src, rx, ry)
    })
}

/// 對話框：背景是變暗的畫面一，中間橫帶取自對話框截圖
pub fn compose_dialog(home: &Frame, dialog: &Frame, size: (usize, usize), l: &Layout) -> Frame {
    compose(size, |x, y| {
        let p = crate::config::Point { x, y };
        let (rx, ry) = l.dialog.invert(p);
        if (363.0..761.0).contains(&ry) {
            at_ref(dialog, rx, ry)
        } else {
            let (rx, ry) = l.home.invert(p);
            at_ref(home, rx, ry).map(|c| c * 0.29)
        }
    })
}

fn at_ref(src: &Frame, x: f64, y: f64) -> [f64; 3] {
    let k = src.width as f64 / REF_W;
    src.sample((x + 0.5) * k - 0.5, (y + 0.5) * k - 0.5)
}

fn compose(size: (usize, usize), f: impl Fn(f64, f64) -> [f64; 3]) -> Frame {
    let mut out = Frame::solid(size.0, size.1, 0);
    for y in 0..size.1 {
        for x in 0..size.0 {
            let c = f((x as f64 + 0.5) / size.0 as f64, (y as f64 + 0.5) / size.1 as f64);
            let i = (y * size.0 + x) * 4;
            for (o, v) in out.bgra[i..i + 3].iter_mut().zip(c) {
                *o = v.round() as u8;
            }
        }
    }
    out
}

/// 安全設定的前 n 列開關是停用的：兩邊都是淺色，看不出開或關
pub fn disabled(src: &Frame, l: &Layout, n: usize) -> Frame {
    let (mut f, dx) = (src.clone(), l.rows.dx());
    for (i, y) in l.rows.switches().into_iter().take(n).enumerate() {
        f.fill_at(&l.home, (704.0 + dx, y - 27.0, 908.0 + dx, y + 27.0), 203);
        f.fill_at(&l.home, (908.0 + dx, y - 27.0, 1111.0 + dx, y + 27.0), 209 - 10 * i as u8);
    }
    f
}

/// 把清單區（y 170 以下）往上捲 dy（基準座標）。只適用於縮放等於寬度比例的截圖
pub fn scrolled(src: &Frame, dy: f64) -> Frame {
    let mut f = src.clone();
    let k = src.width as f64 / REF_W;
    let at = |v: f64| (v * k).round() as usize;
    let x1 = at(1130.0) * 4;
    for y in at(170.0)..at(960.0 - dy) {
        let from = (y + at(dy)) * src.width * 4;
        f.bgra[y * src.width * 4..][..x1].copy_from_slice(&src.bgra[from..][..x1]);
    }
    f
}

/// 加上固定的亮度雜訊
pub fn noisy(src: &Frame, amount: u32) -> Frame {
    let (mut f, mut s) = (src.clone(), 12345u32);
    for p in f.bgra.chunks_exact_mut(4) {
        s = s.wrapping_mul(1664525).wrapping_add(1013904223);
        let d = (s >> 16) % (2 * amount + 1);
        for c in &mut p[..3] {
            *c = (*c as i32 + d as i32 - amount as i32).clamp(0, 255) as u8;
        }
    }
    f
}

/// 蓋上第三方覆蓋層：左上與右上的監測文字、左側的語音名單
pub fn overlaid(src: &Frame, v: &View) -> Frame {
    let mut f = src.clone();
    for x0 in [20.0, 1420.0] {
        for i in 0..40 {
            let x = x0 + i as f64 * 14.0;
            f.fill_at(v, (x, 16.0, x + 8.0, 34.0), 220);
        }
    }
    for i in 0..12 {
        let y = 250.0 + i as f64 * 39.0;
        f.fill_at(v, (28.0, y, 60.0, y + 30.0), 60);
        f.fill_at(v, (64.0, y + 4.0, 236.0, y + 26.0), 130);
    }
    f
}
