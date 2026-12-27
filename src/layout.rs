//! 座標換算：把 2000x1125 截圖上的基準座標，換算成實際遊戲畫面的比例（0–1）。
//!
//! 畫面一（設定）與畫面二（兌換視窗）的對齊方式不同，所以各用一組換算：
//! 實測 16:10 時，畫面一依寬度縮放並靠上，底部按鈕則靠下。
//! 換算不是寫死的，每次開始都由 locate 從畫面找出來。

use serde::{Deserialize, Serialize};

use crate::config::{Point, Points, REF_H, REF_W};

pub type Rect = (f64, f64, f64, f64);

/// 底部按鈕列（回饋建議、聯繫客服）上緣到畫面下緣的安全距離（基準座標）
const BOTTOM_BAR: f64 = 125.0;

/// 畫面一的版型。不同啟動器的遊戲版本，「帳戶資訊」的列數不同
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Rows {
    /// 用戶中心、兌換碼、帳號綁定
    #[default]
    Three,
    /// 兌換碼、帳號綁定
    Two,
}

impl Rows {
    pub const ALL: [Rows; 2] = [Rows::Three, Rows::Two];

    pub fn label(self) -> &'static str {
        match self {
            Rows::Three => "三列版型",
            Rows::Two => "兩列版型",
        }
    }

    /// 「帳戶資訊」每一列的 >>（基準座標 y）。兌換碼一律是倒數第二個
    pub fn buttons(self) -> &'static [f64] {
        match self {
            Rows::Three => &[273.0, 343.0, 413.0],
            Rows::Two => &[273.0, 343.0],
        }
    }

    pub fn entry_y(self) -> f64 {
        let b = self.buttons();
        b[b.len() - 2]
    }

    /// 不該有 >> 的位置：第一列的上面一列、最後一列的下面一列、「安全設定」標題列。
    /// 少了這個檢查，三列版型的一部分會被當成兩列版型
    pub fn gaps(self) -> [f64; 3] {
        let b = self.buttons();
        [b[0] - 70.0, b[b.len() - 1] + 70.0, self.header_y()]
    }

    /// 「安全設定」標題列
    pub fn header_y(self) -> f64 {
        self.buttons().last().unwrap() + 84.0
    }

    /// 安全設定的前四列開關
    pub fn switches(self) -> [f64; 4] {
        [0.0, 70.0, 140.0, 210.0].map(|d| self.header_y() + 80.0 + d)
    }

    /// 清單右側內容相對於三列版型的水平位移
    pub fn dx(self) -> f64 {
        match self {
            Rows::Three => 0.0,
            Rows::Two => -5.5,
        }
    }
}

/// 比例 = 縮放 × 基準比例 + 位移。16:9 時是 1、0
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub scale_x: f64,
    pub scale_y: f64,
    pub x: f64,
    pub y: f64,
}

impl View {
    pub const IDENTITY: View = View { scale_x: 1.0, scale_y: 1.0, x: 0.0, y: 0.0 };

    /// 還沒掃描時的猜測：等比縮放、靠左上。只用來判斷大概是什麼畫面，不用來點擊
    pub fn guess(size: (usize, usize)) -> Self {
        Self::from_pixels((size.0 as f64 / REF_W).min(size.1 as f64 / REF_H), 0.0, 0.0, size)
    }

    /// 像素座標 = scale × 基準座標 + (dx, dy)
    pub fn from_pixels(scale: f64, dx: f64, dy: f64, size: (usize, usize)) -> Self {
        let (w, h) = (size.0 as f64, size.1 as f64);
        Self { scale_x: scale * REF_W / w, scale_y: scale * REF_H / h, x: dx / w, y: dy / h }
    }

    /// 基準座標 1 單位等於幾個像素
    pub fn pixel_scale(&self, width: usize) -> f64 {
        self.scale_x * width as f64 / REF_W
    }

    pub fn to_x(&self, x: f64) -> f64 {
        self.scale_x * (x / REF_W) + self.x
    }

    pub fn to_y(&self, y: f64) -> f64 {
        self.scale_y * (y / REF_H) + self.y
    }

    pub fn point(&self, x: f64, y: f64) -> Point {
        Point { x: self.to_x(x), y: self.to_y(y) }
    }

    pub fn rect(&self, r: Rect) -> Rect {
        (self.to_x(r.0), self.to_y(r.1), self.to_x(r.2), self.to_y(r.3))
    }

    /// 換回基準座標
    pub fn invert(&self, p: Point) -> (f64, f64) {
        ((p.x - self.x) / self.scale_x * REF_W, (p.y - self.y) / self.scale_y * REF_H)
    }

    fn valid(&self) -> bool {
        [self.scale_x, self.scale_y].iter().all(|v| (0.1..=10.0).contains(v))
            && [self.x, self.y].iter().all(|v| (-5.0..=5.0).contains(v))
    }
}

/// 校準結果，和當時的遊戲畫面大小一起存進設定檔
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Calibration {
    pub width: usize,
    pub height: usize,
    /// 校準時間，只用來顯示
    #[serde(default)]
    pub time: String,
    #[serde(default)]
    pub manual: bool,
    #[serde(default)]
    pub rows: Rows,
    pub home: View,
    pub dialog: View,
}

impl Calibration {
    /// 比例相同、只是解析度不同時可以直接換算（容許一兩個像素的進位）
    pub fn fits(&self, size: (usize, usize)) -> bool {
        let (w, h) = (size.0 as f64, size.1 as f64);
        (w * self.height as f64 / self.width as f64 - h).abs() <= (h * 0.003).max(1.5)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.width == 0 || self.height == 0 || !self.home.valid() || !self.dialog.valid() {
            return Err("校準資料不正確，請刪除設定檔裡的 [calibration] 後重新校準".into());
        }
        Ok(())
    }
}

/// 這次執行使用的換算與點擊位置
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub rows: Rows,
    /// 檢查「兌換碼」那一列的文字寬度。手動校準是使用者指定的列，不檢查
    pub check_label: bool,
    pub home: View,
    pub dialog: View,
    pub points: Points,
}

impl Layout {
    pub fn new(rows: Rows, home: View, dialog: View) -> Self {
        let mut l = Self { rows, check_label: true, home, dialog, points: Points::default() };
        l.points = Points {
            entry: home.point(1079.5 + rows.dx(), rows.entry_y()),
            input: dialog.point(1010.0, 571.0),
            confirm: dialog.point(1067.0, 737.0),
            blank: l.blank_candidates()[0],
        };
        l
    }

    /// 之前存下的校準
    pub fn from_calibration(c: &Calibration, points: &Points) -> Self {
        Self { check_label: !c.manual, points: points.clone(), ..Self::new(c.rows, c.home, c.dialog) }
    }

    /// 寫進紀錄，方便查別台電腦的問題
    pub fn describe(&self, size: (usize, usize)) -> String {
        let px = |p: Point| format!("({:.0},{:.0})", p.x * size.0 as f64, p.y * size.1 as f64);
        let view = |v: &View| {
            format!("縮放 {:.3} 位移 ({:.0},{:.0})", v.pixel_scale(size.0), v.x * size.0 as f64, v.y * size.1 as f64)
        };
        let p = &self.points;
        format!(
            "{}，遊戲畫面 {}x{}｜設定 {}｜視窗 {}｜>> {}、輸入框 {}、確認 {}、空白處 {}",
            self.rows.label(), size.0, size.1, view(&self.home), view(&self.dialog),
            px(p.entry), px(p.input), px(p.confirm), px(p.blank)
        )
    }

    /// 右側空白裡，不會碰到設定項目、對話框、底部按鈕的範圍：(左, 上, 右, 下)。
    /// 先是對話框下方，再來是對話框上方
    fn blank_zones(&self) -> [Rect; 2] {
        let left = self.home.to_x(1160.0);
        let bottom = 1.0 - BOTTOM_BAR / REF_H * self.home.scale_y;
        [
            (left, self.dialog.to_y(770.0), 1.0, bottom),
            (left, self.home.to_y(120.0), 1.0, self.dialog.to_y(355.0)),
        ]
    }

    /// 建議的空白處，依優先順序。16:9 時第一個就是截圖上的 (1700, 880)
    pub fn blank_candidates(&self) -> Vec<Point> {
        let mut out = Vec::new();
        for z in self.blank_zones() {
            for fy in [110.0 / 230.0, 0.3, 0.7] {
                for x in [1700.0, 1500.0, 1350.0, 1800.0] {
                    let p = Point { x: self.home.to_x(x).min(0.92), y: z.1 + (z.3 - z.1) * fy };
                    out.push(p);
                }
            }
        }
        // 對話框下方太窄時，優先用上方
        if !self.blank_ok(out[0]) {
            out.sort_by_key(|p| !self.blank_ok(*p));
        }
        out
    }

    pub fn blank_ok(&self, p: Point) -> bool {
        // 容許浮點誤差
        self.blank_zones().iter().any(|z| p.x >= z.0 - 1e-9 && p.x < 1.0 && p.y > z.1 && p.y <= z.3 + 1e-9)
    }

    pub fn check_blank(&self) -> Result<(), String> {
        if self.blank_ok(self.points.blank) {
            return Ok(());
        }
        let [a, b] = self.blank_zones();
        Err(format!(
            "「空白處」必須在右側空白：X {:.2} 以上，Y {:.3}–{:.3}（或 {:.3}–{:.3}），才不會點到設定、對話框或客服按鈕",
            a.0, a.1, a.3, b.1, b.3
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(p: Point, size: (usize, usize)) -> (i64, i64) {
        ((p.x * size.0 as f64).round() as i64, (p.y * size.1 as f64).round() as i64)
    }

    #[test]
    fn redeem_row_is_second_to_last() {
        assert_eq!(Rows::Three.entry_y(), 343.0);
        assert_eq!(Rows::Two.entry_y(), 273.0);
        assert_eq!(Rows::Three.switches(), [577.0, 647.0, 717.0, 787.0]);
        assert_eq!(Rows::Two.switches()[0], 507.0);
    }

    /// 16:9 三列版型要和 v0.1.0 的點擊位置一致（>> 中心取整差 1 像素以內）
    #[test]
    fn sixteen_by_nine_matches_v0_1_0() {
        let size = (2560, 1440);
        let p = Layout::new(Rows::Three, View::IDENTITY, View::IDENTITY).points;
        let old = Points::default();
        for (a, b) in [(p.entry, old.entry), (p.input, old.input), (p.confirm, old.confirm), (p.blank, old.blank)] {
            let (a, b) = (px(a, size), px(b, size));
            assert!((a.0 - b.0).abs() <= 1 && a.1 == b.1, "{a:?} {b:?}");
        }
    }

    #[test]
    fn calibration_follows_resolution_but_not_ratio() {
        let v = View::from_pixels(1.28, 0.0, 0.0, (2560, 1600));
        let c = Calibration {
            width: 2560, height: 1600, time: String::new(), manual: false, rows: Rows::Two, home: v, dialog: v,
        };
        assert!(c.fits((1920, 1200)));
        let l = Layout::from_calibration(&c, &Layout::new(Rows::Two, v, v).points);
        assert_eq!(px(l.points.entry, (1920, 1200)), (1031, 262));
        for size in [(1920, 1080), (3440, 1440), (1920, 1160)] {
            assert!(!c.fits(size), "{size:?}");
        }
    }
}
