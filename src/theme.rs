//! 視覺元件：配色與兌換碼網頁成套（深藍綠底、金色主要操作、朱紅印章、面板切角），圖示都用線條繪製。

use eframe::egui::{
    self, epaint::PathStroke, pos2, vec2, Color32, FontFamily, FontId, Pos2, Rect, Response, RichText, Sense, Shape,
    Stroke, TextStyle, Ui, WidgetInfo, WidgetType,
};

pub const BG: Color32 = Color32::from_rgb(0x0b, 0x11, 0x15);
pub const PANEL: Color32 = Color32::from_rgb(0x11, 0x1b, 0x21);
pub const PANEL_2: Color32 = Color32::from_rgb(0x17, 0x24, 0x2c);
pub const LINE: Color32 = Color32::from_rgb(0x2c, 0x44, 0x49);
pub const LINE_BTN: Color32 = Color32::from_rgb(0x4a, 0x6b, 0x74);
pub const TEXT: Color32 = Color32::from_rgb(0xe6, 0xef, 0xef);
pub const MUTED: Color32 = Color32::from_rgb(0x8a, 0xa0, 0xa4);
pub const GOLD: Color32 = Color32::from_rgb(0xe0, 0xbb, 0x5c);
pub const GOLD_HI: Color32 = Color32::from_rgb(0xec, 0xca, 0x72);
pub const SEAL: Color32 = Color32::from_rgb(0xb8, 0x32, 0x2a);
pub const SEAL_HI: Color32 = Color32::from_rgb(0xc8, 0x3e, 0x35);
pub const OK: Color32 = Color32::from_rgb(0x7f, 0xcf, 0x8f);
pub const WARN: Color32 = Color32::from_rgb(0xe8, 0xb0, 0x4a);
pub const BAD: Color32 = Color32::from_rgb(0xef, 0x8a, 0x7f);

const RADIUS: f32 = 2.0;
/// 按鈕高度（點）
pub const BTN_H: f32 = 40.0;
pub const PRIMARY_H: f32 = 48.0;

/// 半透明色疊在面板上的結果（顏色 c 佔 12%）
fn tint(c: Color32) -> Color32 {
    let mix = |a: u8, b: u8| (a as f32 * 0.12 + b as f32 * 0.88) as u8;
    Color32::from_rgb(mix(c.r(), PANEL.r()), mix(c.g(), PANEL.g()), mix(c.b(), PANEL.b()))
}

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn strong(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(bold()).size(size)
}

pub fn small(text: impl Into<String>) -> RichText {
    RichText::new(text).size(13.0).color(MUTED)
}

pub fn hint(ui: &mut Ui, text: impl Into<String>) {
    ui.add(egui::Label::new(small(text)).wrap());
}

/// 載入系統中文字型（egui 內建字型沒有中文；雅黑補上遊戲介面的簡體字）並套用配色
pub fn setup(ctx: &egui::Context) {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let mut fonts = egui::FontDefinitions::default();
    let mut load = |file: &str| {
        let bytes = std::fs::read(format!("{dir}\\Fonts\\{file}")).ok()?;
        fonts.font_data.insert(file.into(), egui::FontData::from_owned(bytes));
        Some(file.to_string())
    };
    let regular: Vec<String> = ["msjh.ttc", "msyh.ttc"].into_iter().filter_map(&mut load).collect();
    let mut heavy: Vec<String> = ["msjhbd.ttc", "msyhbd.ttc"].into_iter().filter_map(&mut load).collect();
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    prop.splice(0..0, regular.iter().cloned());
    heavy.extend(prop.iter().cloned());
    fonts.families.insert(bold(), heavy);
    fonts.families.entry(FontFamily::Monospace).or_default().extend(regular);
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.text_styles = [
            (TextStyle::Heading, FontId::new(18.0, bold())),
            (TextStyle::Body, FontId::proportional(15.0)),
            (TextStyle::Button, FontId::proportional(15.0)),
            (TextStyle::Monospace, FontId::monospace(15.0)),
            (TextStyle::Small, FontId::proportional(13.0)),
        ]
        .into();
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size = vec2(44.0, 34.0);
        s.spacing.icon_width = 20.0;
        s.spacing.icon_width_inner = 12.0;
        s.spacing.icon_spacing = 8.0;
        s.spacing.combo_width = 200.0;
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.interaction.selectable_labels = false;

        let v = &mut s.visuals;
        v.panel_fill = BG;
        v.window_fill = PANEL_2;
        v.window_stroke = Stroke::new(1.0_f32, LINE_BTN);
        v.menu_rounding = RADIUS.into();
        v.window_rounding = RADIUS.into();
        v.extreme_bg_color = BG;
        v.hyperlink_color = GOLD;
        v.selection.bg_fill = Color32::from_rgb(0x5a, 0x4c, 0x28);
        v.selection.stroke = Stroke::new(1.0_f32, GOLD);
        let w = &mut v.widgets;
        for (state, fill, line, text) in [
            (&mut w.noninteractive, PANEL, LINE, TEXT),
            (&mut w.inactive, BG, LINE_BTN, TEXT),
            (&mut w.hovered, tint(GOLD), GOLD, GOLD_HI),
            (&mut w.active, tint(GOLD), GOLD_HI, GOLD_HI),
            (&mut w.open, PANEL_2, GOLD, TEXT),
        ] {
            state.bg_fill = fill;
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0_f32, line);
            state.fg_stroke = Stroke::new(1.5_f32, text);
            state.rounding = RADIUS.into();
            state.expansion = 0.0;
        }
    });
}

// ---------------------------------------------------------------- 圖示

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Paste,
    Play,
    Stop,
    Refresh,
    Copy,
    Export,
    Gear,
    Back,
    Close,
    More,
    Check,
    Alert,
    Question,
    Clock,
    Eye,
    Folder,
    Target,
    Pointer,
}

/// 在 24x24 的座標上畫線條圖示，縮放到 r
pub fn icon(painter: &egui::Painter, r: Rect, icon: Icon, color: Color32) {
    let k = r.width() / 24.0;
    let p = |x: f32, y: f32| r.min + vec2(x, y) * k;
    let s = Stroke::new((2.0 * k).max(1.4_f32), color);
    let line = |pts: &[(f32, f32)]| {
        painter.add(Shape::line(pts.iter().map(|&(x, y)| p(x, y)).collect(), PathStroke::from(s)));
    };
    let circle = |x: f32, y: f32, rad: f32| {
        painter.circle_stroke(p(x, y), rad * k, s);
    };
    let dot = |x: f32, y: f32| {
        painter.circle_filled(p(x, y), 1.5 * k, color);
    };
    let arc = |cx: f32, cy: f32, rad: f32, from: f32, to: f32| {
        let pts = (0..=20)
            .map(|i| {
                let a = (from + (to - from) * i as f32 / 20.0).to_radians();
                p(cx + rad * a.cos(), cy + rad * a.sin())
            })
            .collect();
        painter.add(Shape::line(pts, PathStroke::from(s)));
    };
    match icon {
        Icon::Paste => {
            line(&[(8.0, 5.0), (5.0, 5.0), (5.0, 21.0), (19.0, 21.0), (19.0, 5.0), (16.0, 5.0)]);
            line(&[(8.0, 3.0), (16.0, 3.0), (16.0, 7.0), (8.0, 7.0), (8.0, 3.0)]);
            line(&[(9.0, 12.0), (15.0, 12.0)]);
            line(&[(9.0, 16.0), (15.0, 16.0)]);
        }
        Icon::Play => {
            painter.add(Shape::convex_polygon(vec![p(7.0, 4.0), p(20.0, 12.0), p(7.0, 20.0)], color, Stroke::NONE));
        }
        Icon::Stop => {
            painter.rect_filled(Rect::from_min_max(p(6.0, 6.0), p(18.0, 18.0)), 1.0, color);
        }
        Icon::Refresh => {
            arc(12.0, 12.0, 8.0, 45.0, 330.0);
            line(&[(20.0, 3.5), (20.0, 9.0), (14.5, 9.0)]);
        }
        Icon::Copy => {
            line(&[(9.0, 9.0), (21.0, 9.0), (21.0, 21.0), (9.0, 21.0), (9.0, 9.0)]);
            line(&[(5.0, 15.0), (3.0, 15.0), (3.0, 3.0), (15.0, 3.0), (15.0, 5.0)]);
        }
        Icon::Export => {
            line(&[(12.0, 3.0), (12.0, 15.0)]);
            line(&[(6.5, 9.5), (12.0, 15.0), (17.5, 9.5)]);
            line(&[(4.0, 20.0), (20.0, 20.0)]);
        }
        Icon::Gear => {
            // 調整滑桿：比齒輪在小尺寸更清楚
            for (y, x) in [(6.0, 15.0), (12.0, 8.0), (18.0, 13.0)] {
                line(&[(3.0, y), (x - 2.5, y)]);
                line(&[(x + 2.5, y), (21.0, y)]);
                circle(x, y, 2.5);
            }
        }
        Icon::Back => line(&[(15.0, 5.0), (8.0, 12.0), (15.0, 19.0)]),
        Icon::Close => {
            line(&[(6.0, 6.0), (18.0, 18.0)]);
            line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
        Icon::More => [5.0, 12.0, 19.0].into_iter().for_each(|x| dot(x, 12.0)),
        Icon::Check => line(&[(4.0, 12.5), (9.5, 18.0), (20.0, 6.5)]),
        Icon::Alert => {
            circle(12.0, 12.0, 9.0);
            line(&[(12.0, 7.5), (12.0, 12.8)]);
            dot(12.0, 16.3);
        }
        Icon::Question => {
            circle(12.0, 12.0, 9.0);
            arc(12.0, 9.8, 2.8, 180.0, 400.0);
            line(&[(14.0, 11.8), (12.0, 13.6)]);
            dot(12.0, 16.8);
        }
        Icon::Clock => {
            circle(12.0, 12.0, 9.0);
            line(&[(12.0, 7.0), (12.0, 12.0), (15.5, 14.0)]);
        }
        Icon::Eye => {
            arc(12.0, 17.0, 11.0, 207.0, 333.0);
            arc(12.0, 7.0, 11.0, 27.0, 153.0);
            circle(12.0, 12.0, 3.0);
        }
        Icon::Folder => {
            line(&[(3.0, 5.0), (9.0, 5.0), (11.0, 8.0), (21.0, 8.0), (21.0, 19.0), (3.0, 19.0), (3.0, 5.0)]);
        }
        Icon::Target => {
            circle(12.0, 12.0, 6.5);
            for l in [[(12.0, 2.5), (12.0, 8.5)], [(12.0, 15.5), (12.0, 21.5)], [(2.5, 12.0), (8.5, 12.0)], [(15.5, 12.0), (21.5, 12.0)]] {
                line(&l);
            }
        }
        Icon::Pointer => {
            line(&[(6.0, 3.5), (6.0, 18.0), (10.0, 14.5), (15.5, 14.0), (6.0, 3.5)]);
            line(&[(10.5, 14.5), (13.0, 20.0)]);
        }
    }
}

/// 佔位並畫一個圖示
pub fn icon_label(ui: &mut Ui, i: Icon, size: f32, color: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    icon(ui.painter(), r, i, color);
}

// ---------------------------------------------------------------- 按鈕

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// 金色：每個畫面最多一個
    Primary,
    /// 朱紅：停止、確定清除
    Danger,
    /// 細框：次要操作
    Line,
    /// 沒有框
    Ghost,
}

pub struct Btn<'a> {
    kind: Kind,
    icon: Option<Icon>,
    text: &'a str,
    width: Option<f32>,
    icon_only: bool,
}

pub fn btn(kind: Kind, icon: Icon, text: &str) -> Btn<'_> {
    Btn { kind, icon: Some(icon), text, width: None, icon_only: false }
}

/// 只有圖示的按鈕；text 會變成提示與朗讀名稱
pub fn icon_btn(icon: Icon, text: &str) -> Btn<'_> {
    Btn { kind: Kind::Ghost, icon: Some(icon), text, width: None, icon_only: true }
}

impl Btn<'_> {
    pub fn width(mut self, w: f32) -> Self {
        self.width = Some(w);
        self
    }

    pub fn show(self, ui: &mut Ui, enabled: bool) -> Response {
        // 可用時直接畫，horizontal_wrapped 才會正確換行
        if enabled && ui.is_enabled() {
            self.paint(ui)
        } else {
            ui.add_enabled_ui(false, |ui| self.paint(ui)).inner
        }
    }

    fn paint(self, ui: &mut Ui) -> Response {
        let big = matches!(self.kind, Kind::Primary | Kind::Danger) && self.width.is_some();
        let font = FontId::new(if big { 17.0 } else { 15.0 }, bold());
        let galley = ui.painter().layout_no_wrap(self.text.to_owned(), font, Color32::PLACEHOLDER);
        let icon_w = if self.icon.is_some() { 18.0 } else { 0.0 };
        let gap = if self.icon.is_some() && !self.icon_only { 8.0 } else { 0.0 };
        let content = icon_w + gap + if self.icon_only { 0.0 } else { galley.size().x };
        let size = if self.icon_only {
            vec2(36.0, 36.0)
        } else {
            vec2(self.width.unwrap_or(content + 28.0), if big { PRIMARY_H } else { BTN_H })
        };
        let (r, resp) = ui.allocate_exact_size(size, Sense::click());
        let enabled = ui.is_enabled();
        resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, self.text));

        let hot = enabled && (resp.hovered() || resp.is_pointer_button_down_on());
        let (fill, line, fg) = match (self.kind, hot) {
            (Kind::Primary, false) => (GOLD, GOLD, BG),
            (Kind::Primary, true) => (GOLD_HI, GOLD_HI, BG),
            (Kind::Danger, false) => (SEAL, SEAL, Color32::WHITE),
            (Kind::Danger, true) => (SEAL_HI, SEAL_HI, Color32::WHITE),
            (Kind::Line, false) => (Color32::TRANSPARENT, LINE_BTN, TEXT),
            (Kind::Line, true) => (tint(GOLD), GOLD, GOLD_HI),
            (Kind::Ghost, false) => (Color32::TRANSPARENT, Color32::TRANSPARENT, MUTED),
            (Kind::Ghost, true) => (tint(GOLD), Color32::TRANSPARENT, GOLD_HI),
        };
        let p = ui.painter();
        // 按下時整體內縮 1 點，不影響版面
        let body = if resp.is_pointer_button_down_on() { r.shrink(1.0) } else { r };
        p.rect(body, RADIUS, fill, Stroke::new(1.0_f32, line));
        if resp.has_focus() {
            p.rect_stroke(r.expand(3.0), RADIUS, Stroke::new(2.0_f32, GOLD));
        }
        let mut x = r.center().x - content / 2.0;
        if let Some(i) = self.icon {
            icon(p, Rect::from_min_size(pos2(x, r.center().y - 9.0), vec2(18.0, 18.0)), i, fg);
            x += icon_w + gap;
        }
        if !self.icon_only {
            p.galley(pos2(x, r.center().y - galley.size().y / 2.0), galley, fg);
        }
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        if self.icon_only { resp.on_hover_text(self.text) } else { resp }
    }
}

// ---------------------------------------------------------------- 版面

/// 切掉右上與左下角的外框
fn cut_corners(r: Rect, cut: f32) -> Vec<Pos2> {
    vec![
        r.left_top(),
        pos2(r.right() - cut, r.top()),
        pos2(r.right(), r.top() + cut),
        r.right_bottom(),
        pos2(r.left() + cut, r.bottom()),
        pos2(r.left(), r.bottom() - cut),
    ]
}

pub fn panel<T>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> T) -> T {
    let bg = ui.painter().add(Shape::Noop);
    let out = egui::Frame::none().inner_margin(16.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    let r = out.response.rect.shrink(0.5);
    ui.painter().set(bg, Shape::convex_polygon(cut_corners(r, 12.0), PANEL, PathStroke::new(1.0_f32, LINE)));
    ui.add_space(4.0);
    out.inner
}

/// 面板標題：左邊一條金線，右邊可放說明
pub fn heading(ui: &mut Ui, title: &str, right: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(3.0, 18.0), Sense::hover());
        ui.painter().rect_filled(r, 0.0, GOLD);
        ui.label(strong(title, 17.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
    });
}

/// 印章：朱紅切角方塊，裡面一個「兌」
pub fn seal(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
    let p = ui.painter();
    p.add(Shape::convex_polygon(cut_corners(r, 5.0), SEAL, Stroke::NONE));
    p.rect_stroke(r.shrink(4.5), 1.0, Stroke::new(1.0_f32, Color32::from_rgb(0xe9, 0xc4, 0xb8)));
    p.text(r.center(), egui::Align2::CENTER_CENTER, "兌", FontId::new(17.0, bold()), Color32::from_rgb(0xff, 0xf7, 0xec));
}

/// 訊息框：左側色條＋圖示＋標題＋說明。回傳是否按了關閉
pub fn banner(ui: &mut Ui, i: Icon, color: Color32, title: &str, detail: &str) -> bool {
    let mut closed = false;
    let out = egui::Frame::none()
        .fill(tint(color))
        .inner_margin(egui::Margin { left: 14.0, right: 6.0, top: 8.0, bottom: 10.0 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(20.0, 28.0), Sense::hover());
                icon(ui.painter(), Rect::from_center_size(r.center(), vec2(20.0, 20.0)), i, color);
                let w = ui.available_width() - 44.0;
                ui.vertical(|ui| {
                    ui.set_width(w);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.add_space(3.0);
                    ui.add(egui::Label::new(strong(title, 15.0).color(color)).wrap());
                    if !detail.is_empty() {
                        ui.add(egui::Label::new(RichText::new(detail).size(14.0)).wrap());
                    }
                });
                closed = icon_btn(Icon::Close, "關閉訊息").show(ui, true).clicked();
            });
        });
    let r = out.response.rect;
    ui.painter().rect_filled(Rect::from_min_max(r.min, pos2(r.left() + 3.0, r.bottom())), 0.0, color);
    ui.add_space(4.0);
    closed
}

pub fn progress(ui: &mut Ui, done: usize, total: usize) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::ProgressIndicator, true, format!("{done} / {total}")));
    let p = ui.painter();
    p.rect(r, RADIUS, BG, Stroke::new(1.0_f32, LINE_BTN));
    let ratio = done as f32 / total.max(1) as f32;
    let mut bar = r.shrink(2.0);
    bar.set_width(bar.width() * ratio);
    p.rect_filled(bar, 1.0, GOLD);
}
