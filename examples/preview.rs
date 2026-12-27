//! 開發用：用假資料把每個畫面存成 PNG 後自動關閉。不提權、不監聽快捷鍵、不送任何輸入。
//! 需要 preview feature，正式 exe 不含這些程式碼。
//! 用法：cargo run --features preview --example preview -- <輸出資料夾>

use eframe::egui::{self, vec2, Vec2};
use redeem_helper::{
    app,
    codes::{Status, Store},
    config::Config,
    engine::{self, Job, Level, Notice, Phase},
    flow::Stop,
    layout::{Calibration, Rows, View},
};

type Setup = fn(&mut app::App);

/// (檔名, 視窗大小, 縮放, 準備畫面, 依序點擊的位置)；位置 x<0 表示按 Tab
const SCENES: &[(&str, Vec2, f32, Setup, &[(f32, f32)])] = &[
    ("01-empty", vec2(520.0, 700.0), 1.0, |_| fill(0, 0), &[]),
    ("02-list", vec2(520.0, 700.0), 1.0, |_| fill(20, 0), &[]),
    ("03-waiting", vec2(520.0, 700.0), 1.0, |_| {
        fill(20, 0);
        engine::preview(Phase::Waiting(Job::Redeem), None);
    }, &[]),
    ("04-running", vec2(520.0, 700.0), 1.0, running, &[]),
    ("05-done", vec2(520.0, 700.0), 1.0, done, &[]),
    ("06-error", vec2(520.0, 700.0), 1.0, error, &[]),
    ("07-settings", vec2(520.0, 1240.0), 1.0, |a| {
        fill(4, 0);
        engine::log("全部處理完成：可能成功 2、可能失敗 1、結果不明 1");
        a.tab = app::Tab::Settings;
    }, &[]),
    ("08-min-running", vec2(420.0, 480.0), 1.0, running, &[]),
    ("09-min-error", vec2(420.0, 480.0), 1.0, error, &[]),
    ("10-min-list", vec2(420.0, 480.0), 1.0, |_| fill(20, 4), &[]),
    ("11-min-settings", vec2(420.0, 480.0), 1.0, |a| a.tab = app::Tab::Settings, &[]),
    ("12-150pct-list", vec2(520.0, 700.0), 1.5, |_| fill(20, 4), &[]),
    ("13-150pct-done", vec2(520.0, 700.0), 1.5, done, &[]),
    ("14-150pct-min-empty", vec2(420.0, 480.0), 1.5, |_| fill(0, 0), &[]),
    ("15-focus", vec2(520.0, 700.0), 1.0, |_| fill(20, 4), &[(-1.0, 0.0), (-1.0, 0.0), (-1.0, 0.0)]),
    ("16-menu", vec2(520.0, 700.0), 1.0, |_| fill(20, 4), &[(470.0, 640.0)]),
    ("17-clear-confirm", vec2(520.0, 700.0), 1.0, |_| fill(20, 4), &[(470.0, 640.0), (420.0, 558.0)]),
    ("18-advanced", vec2(520.0, 1240.0), 1.0, |a| a.tab = app::Tab::Settings, &[(90.0, 865.0), (90.0, 822.0)]),
    ("19-calibrate-wait", vec2(520.0, 700.0), 1.0, |_| {
        fill(20, 0);
        engine::preview(Phase::Waiting(Job::Calibrate), None);
    }, &[]),
    ("20-calibrate-manual", vec2(420.0, 480.0), 1.0, |_| {
        fill(20, 0);
        let text = "第 1 / 4 步：剛才可能打開了別的頁面，請先手動關掉。回到「設定 → 其他」後，用左鍵點「兌換碼（兑换码）」那一列右邊的 >>";
        engine::preview(Phase::Locating(text.into()), None);
    }, &[]),
    ("21-calibrated", vec2(520.0, 700.0), 1.0, calibrated, &[]),
    ("22-min-calibrated", vec2(420.0, 480.0), 1.0, |_| {
        fill(20, 4);
        calibration();
    }, &[]),
    ("23-settings-calibrated", vec2(520.0, 1240.0), 1.0, |a| {
        calibration();
        a.tab = app::Tab::Settings;
    }, &[]),
    ("24-not-found", vec2(520.0, 700.0), 1.0, |_| {
        fill(20, 0);
        let why = "請先在遊戲打開「設定 → 其他」，清單捲到最上面，滑鼠移到右邊空白處";
        engine::preview(Phase::Idle, Some(Stop::NotHome(why.into(), String::new()).notice()));
    }, &[]),
    ("25-150pct-min-calibrate", vec2(420.0, 480.0), 1.5, |_| engine::preview(Phase::Waiting(Job::Calibrate), None), &[]),
];

fn calibration() {
    let v = View::IDENTITY;
    let calibration =
        Some(Calibration { width: 2560, height: 1600, time: "12-28 14:05".into(), manual: true, rows: Rows::Two, home: v, dialog: v });
    engine::preview_config(Config { calibration, ..Config::default() });
}

fn calibrated(_: &mut app::App) {
    fill(20, 0);
    calibration();
    let detail = "手動校準，遊戲畫面 2560x1600，兩列版型。沒有送出任何兌換碼，可以直接按開始。";
    engine::preview(Phase::Idle, Some(Notice { level: Level::Ok, title: "校準完成，位置正確".into(), detail: detail.into() }));
}

fn fill(total: usize, processed: usize) {
    engine::preview(Phase::Idle, None);
    engine::retain(|_| false).unwrap();
    if total == 0 {
        return;
    }
    let mut codes: Vec<String> = (1..=total).map(|i| format!("SAMPLE{i:03}")).collect();
    codes[1] = "VERYLONGSAMPLECODE".repeat(4);
    engine::add_text(&codes.join("\n")).unwrap();
    for (i, code) in codes.iter().take(processed).enumerate() {
        let (s, note) = [
            (Status::LikelyOk, "視窗自動關閉，回到設定"),
            (Status::LikelyFail, "確認後仍停在兌換視窗"),
            (Status::LikelyOk, "出現其他畫面（可能是獎勵視窗）"),
            (Status::Unknown, "之後才跳出其他畫面，請自行核對"),
        ][i % 4];
        engine::preview_status(code, s, note);
    }
}

fn running(_: &mut app::App) {
    fill(20, 7);
    engine::preview(Phase::Running { index: 7, total: 20, code: "SAMPLE008".into() }, None);
}

fn done(_: &mut app::App) {
    fill(8, 8);
    let detail = "可能成功 4、可能失敗 2、結果不明 2。請對照截圖確認，可能失敗的可以再跑一次。";
    engine::preview(Phase::Idle, Some(Notice { level: Level::Ok, title: "全部處理完成，共 8 筆".into(), detail: detail.into() }));
}

fn error(_: &mut app::App) {
    fill(20, 2);
    engine::preview(Phase::Idle, Some(Stop::NoReturn("量測值".into()).notice()));
}

struct Preview {
    app: app::App,
    out: std::path::PathBuf,
    scene: usize,
    frame: u32,
    native: f32,
}

impl eframe::App for Preview {
    /// 只在這個預覽視窗內模擬點擊，不會送出系統輸入；也忽略真正的滑鼠，截圖才會一致
    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        raw.events.retain(|e| matches!(e, egui::Event::Screenshot { .. }));
        raw.focused = true;
        let Some(&(.., clicks)) = SCENES.get(self.scene) else { return };
        let step = self.frame as usize;
        if step < 20 || (step - 20) / 10 >= clicks.len() {
            return;
        }
        let (x, y) = clicks[(step - 20) / 10];
        let (phase, modifiers) = ((step - 20) % 10, egui::Modifiers::NONE);
        let pos = egui::pos2(x, y);
        raw.events.extend(match phase {
            0 if x < 0.0 => Some(egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers }),
            1 if x >= 0.0 => Some(egui::Event::PointerMoved(pos)),
            3 | 5 if x >= 0.0 => Some(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: phase == 3,
                modifiers,
            }),
            _ => None,
        });
    }

    fn update(&mut self, ctx: &egui::Context, f: &mut eframe::Frame) {
        let Some(&(name, size, zoom, setup, _)) = SCENES.get(self.scene) else {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        };
        self.frame += 1;
        match self.frame {
            1 => {
                self.app.tab = app::Tab::Redeem;
                engine::preview_config(Config::default());
                ctx.memory_mut(|m| m.close_popup());
                setup(&mut self.app);
                ctx.set_zoom_factor(zoom / self.native);
            }
            3 => ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size)),
            60 => ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot),
            _ => {}
        }
        self.app.update(ctx, f);
        let shot = ctx.input(|i| {
            i.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None })
        });
        if let Some(img) = shot {
            let [w, h] = img.size;
            let path = self.out.join(format!("{name}.png"));
            image::save_buffer(path, img.as_raw(), w as u32, h as u32, image::ExtendedColorType::Rgba8).unwrap();
            self.scene += 1;
            self.frame = 0;
        }
        // 等視窗真的調整好大小
        std::thread::sleep(std::time::Duration::from_millis(15));
        ctx.request_repaint();
    }
}

fn main() {
    let out = std::path::PathBuf::from(std::env::args().nth(1).expect("請指定輸出資料夾"));
    let progress = out.join("preview-progress.json");
    let _ = std::fs::remove_file(&progress);
    engine::init(Config::default(), Store::load(progress).unwrap().0).unwrap();
    let options = eframe::NativeOptions { viewport: app::viewport().with_active(false), ..Default::default() };
    eframe::run_native(
        "preview",
        options,
        Box::new(|cc| {
            let native = cc.egui_ctx.native_pixels_per_point().unwrap_or(1.0);
            Ok(Box::new(Preview { app: app::create(cc), out, scene: 0, frame: 0, native }))
        }),
    )
    .unwrap();
}
