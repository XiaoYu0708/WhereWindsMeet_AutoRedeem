//! 視窗介面（egui）。主畫面照流程走：貼上清單 → 開始 → 進度 → 結果；其他設定都在設定頁。

use std::time::Duration;

use eframe::egui::{self, vec2, Align, Color32, Layout, RichText, Ui};

use crate::codes::{Item, Status, Which};
use crate::config::{self, Config, ConfirmMode, Delays, Detect, TypeMode};
use crate::engine::{self, Job, Level, Notice, Phase};
use crate::theme::{self, btn, hint, icon_btn, small, strong, Icon, Kind};
use crate::{win, TITLE, VERSION};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Redeem,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Start,
    Stop,
}

/// 需要再按一次確認的清除動作
#[derive(Clone, Copy, PartialEq, Eq)]
enum Clear {
    Done,
    All,
}

pub struct App {
    pub tab: Tab,
    draft: Config,
    applied: Config,
    /// 套用失敗的設定（避免每一幀重試）
    failed: Option<Config>,
    error: Option<String>,
    capturing: Option<Field>,
    manual: String,
    confirm_clear: Option<Clear>,
}

impl Default for App {
    fn default() -> Self {
        let cfg = engine::current_config();
        Self {
            tab: Tab::Redeem,
            draft: cfg.clone(),
            applied: cfg,
            failed: None,
            error: None,
            capturing: None,
            manual: String::new(),
            confirm_clear: None,
        }
    }
}

fn status_style(s: Status) -> (Icon, Color32) {
    match s {
        Status::Pending => (Icon::Clock, theme::MUTED),
        Status::Unknown => (Icon::Question, theme::WARN),
        Status::LikelyOk => (Icon::Check, theme::OK),
        Status::LikelyFail => (Icon::Alert, theme::BAD),
    }
}

fn notify(level: Level, title: impl Into<String>, detail: impl Into<String>) {
    engine::set_notice(Notice { level, title: title.into(), detail: detail.into() });
}

fn add_codes(text: &str) {
    match engine::add_text(text) {
        Ok(a) => {
            let mut skipped = Vec::new();
            if a.existing > 0 {
                skipped.push(format!("{} 筆已在清單裡", a.existing));
            }
            if a.short > 0 {
                skipped.push(format!("{} 筆少於 4 個字", a.short));
            }
            let detail = if skipped.is_empty() { String::new() } else { format!("略過：{}。", skipped.join("、")) };
            if a.added > 0 {
                notify(Level::Ok, format!("已加入 {} 筆兌換碼", a.added), detail);
            } else {
                notify(Level::Warn, "沒有加入新的兌換碼", if detail.is_empty() { "找不到兌換碼。請先在網頁按「複製未兌換」。".into() } else { detail });
            }
        }
        Err(e) => notify(Level::Error, "清單沒有存檔", format!("{e}。請把程式放在可以寫入的資料夾。")),
    }
}

fn paste() {
    match win::clipboard_text() {
        Ok(t) => add_codes(&t),
        Err(e) => notify(Level::Warn, "沒有貼上任何兌換碼", format!("{e}。請先在網頁按「複製未兌換」，再按一次貼上。")),
    }
}

impl App {
    fn apply_changes(&mut self, ctx: &egui::Context) {
        // 校準完成後設定是由背景執行緒寫入的，先同步過來
        let current = engine::current_config();
        if current != self.applied {
            self.draft = current.clone();
            self.applied = current;
            self.failed = None;
        }
        // 拖曳數值時先不存，放開滑鼠才存
        if self.draft == self.applied || ctx.input(|i| i.pointer.any_down()) || self.failed.as_ref() == Some(&self.draft)
        {
            return;
        }
        match engine::update_config(self.draft.clone()) {
            Ok(()) => {
                self.draft = engine::current_config();
                self.applied = self.draft.clone();
                self.failed = None;
                self.error = None;
            }
            Err(e) => {
                self.failed = Some(self.draft.clone());
                self.error = Some(e);
            }
        }
    }

    fn poll_capture(&mut self) {
        let Some(field) = self.capturing else { return };
        if let Some(result) = engine::take_capture() {
            self.capturing = None;
            if let Some(s) = result {
                match field {
                    Field::Start => self.draft.hotkeys.start = s,
                    Field::Stop => self.draft.hotkeys.stop = s,
                }
            }
        } else if !win::foreground_is_self() {
            engine::cancel_capture();
            self.capturing = None;
        }
    }

    // ------------------------------------------------------------ 頂部列

    fn top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.set_height(theme::BTN_H);
            theme::seal(ui);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.set_height(20.0);
                    ui.label(strong("兌換碼", 17.0).color(theme::GOLD));
                    ui.label(strong("自動兌換", 17.0));
                });
                ui.label(small("燕雲十六聲"));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (icon, text, to) = match self.tab {
                    Tab::Redeem => (Icon::Gear, "設定", Tab::Settings),
                    Tab::Settings => (Icon::Back, "返回", Tab::Redeem),
                };
                if btn(Kind::Line, icon, text).show(ui, true).clicked() {
                    self.tab = to;
                }
            });
        });
    }

    fn notice(&mut self, ui: &mut Ui) {
        if let Some(e) = &self.error {
            if theme::banner(ui, Icon::Alert, theme::BAD, "設定沒有儲存", e) {
                self.draft = self.applied.clone();
                self.error = None;
            }
        }
        if let Some(n) = engine::notice() {
            let (icon, color) = match n.level {
                Level::Ok => (Icon::Check, theme::OK),
                Level::Warn => (Icon::Alert, theme::WARN),
                Level::Error => (Icon::Alert, theme::BAD),
            };
            if theme::banner(ui, icon, color, &n.title, &n.detail) {
                engine::clear_notice();
            }
        }
    }

    // ------------------------------------------------------------ 主畫面

    fn redeem_page(&mut self, ui: &mut Ui) {
        let items = engine::items();
        let count = |w: Which| items.iter().filter(|i| w.matches(i.status)).count();
        let (pending, failed) = (count(Which::Pending), count(Which::Failed));
        self.notice(ui); // 放最上面，視窗縮到最小也看得到
        theme::panel(ui, |ui| match engine::phase() {
            Phase::Idle => self.ready(ui, items.len(), pending, failed),
            phase => self.running(ui, phase),
        });
        self.list(ui, &items, pending);
    }

    /// 待命：依清單狀態決定唯一的金色按鈕
    fn ready(&mut self, ui: &mut Ui, total: usize, pending: usize, failed: usize) {
        let w = ui.available_width();
        let hk = self.applied.hotkeys.clone();
        if total == 0 {
            theme::heading(ui, "貼上兌換碼", |_| {});
            hint(ui, "先在兌換碼網頁按「複製未兌換」，再按下面的按鈕。");
            if btn(Kind::Primary, Icon::Paste, "從剪貼簿貼上").width(w).show(ui, true).clicked() {
                paste();
            }
        } else if pending > 0 {
            theme::heading(ui, "準備兌換", |_| {});
            hint(ui, format!("遊戲先打開「設定 → 其他」，清單捲到最上面。\n按開始後 20 秒內切回遊戲，或直接在遊戲裡按 {}。", hk.start));
            let text = format!("開始兌換 {pending} 筆");
            if btn(Kind::Primary, Icon::Play, &text).width(w).show(ui, true).clicked() {
                engine::start(Which::Pending, true);
            }
            ui.horizontal_wrapped(|ui| {
                if btn(Kind::Line, Icon::Paste, "從剪貼簿貼上").show(ui, true).clicked() {
                    paste();
                }
                if failed > 0 {
                    self.rerun(ui, Kind::Line, failed, None);
                }
            });
        } else {
            theme::heading(ui, "清單都處理過了", |_| {});
            hint(ui, "對照截圖資料夾確認結果，或貼上新的兌換碼。");
            if failed > 0 {
                self.rerun(ui, Kind::Primary, failed, Some(w));
                if btn(Kind::Line, Icon::Paste, "從剪貼簿貼上").show(ui, true).clicked() {
                    paste();
                }
            } else if btn(Kind::Primary, Icon::Paste, "從剪貼簿貼上").width(w).show(ui, true).clicked() {
                paste();
            }
        }
        ui.horizontal(|ui| {
            let label = ui.label(small("手動加入"));
            let edit = egui::TextEdit::singleline(&mut self.manual)
                .hint_text(RichText::new("輸入兌換碼").color(theme::MUTED))
                .margin(vec2(10.0, 9.0))
                .desired_width((ui.available_width() - 112.0).max(80.0));
            let edit = ui.add(edit).labelled_by(label.id);
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ready = !self.manual.trim().is_empty();
            if btn(Kind::Line, Icon::Check, "加入").show(ui, ready).clicked() || (enter && ready) {
                add_codes(&std::mem::take(&mut self.manual));
            }
        });
        self.calibration(ui);
    }

    /// 校準狀態一行與次要按鈕
    fn calibration(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let tip = "平常不用按，每次開始都會自動定位。\n用來先測試一次，或自動找不到時手動指定位置";
            if btn(Kind::Line, Icon::Target, "校準位置").show(ui, true).on_hover_text(tip).clicked() {
                engine::calibrate(false);
            }
            ui.add(egui::Label::new(small(self.calibration_status())).wrap());
        });
    }

    fn calibration_status(&self) -> String {
        match &self.applied.calibration {
            None => "位置：開始時自動定位（預設）".into(),
            Some(c) => format!(
                "已校準（{}）{}x{}\n{}",
                if c.manual { "手動" } else { "自動" }, c.width, c.height, c.time
            ),
        }
    }

    fn rerun(&self, ui: &mut Ui, kind: Kind, failed: usize, width: Option<f32>) {
        let text = format!("只重跑可能失敗的 {failed} 筆");
        let mut b = btn(kind, Icon::Refresh, &text);
        if let Some(w) = width {
            b = b.width(w);
        }
        if b.show(ui, true).on_hover_text("包含結果不明的").clicked() {
            engine::start(Which::Failed, true);
        }
    }

    fn running(&self, ui: &mut Ui, phase: Phase) {
        let stop_key = &self.applied.hotkeys.stop;
        if let Phase::Running { index, total, code } = phase {
            theme::heading(ui, "兌換中", |ui| {
                ui.label(strong(format!("第 {} / {total} 筆", index + 1), 15.0));
            });
            ui.add(egui::Label::new(RichText::new(&code).monospace().size(22.0).color(theme::GOLD)).truncate())
                .on_hover_text(&code);
            theme::progress(ui, index, total);
            hint(ui, "執行中不要動滑鼠和鍵盤；切到其他視窗會自動停止。");
        } else if let Phase::Locating(text) = phase {
            theme::heading(ui, "定位中", |_| {});
            hint(ui, text);
        } else if phase == Phase::Waiting(Job::Calibrate) {
            theme::heading(ui, "請切回遊戲", |ui| {
                ui.label(strong("等待中", 15.0).color(theme::WARN));
            });
            hint(ui, "20 秒內切回遊戲，停在「設定 → 其他」，清單捲到最上面。\n自動校準時不要動滑鼠；聽到提示音、看到畫面下方出現提示時，再照著點。");
        } else {
            theme::heading(ui, "請切回遊戲", |ui| {
                ui.label(strong("等待中", 15.0).color(theme::WARN));
            });
            hint(ui, "20 秒內切回遊戲就會自動開始。請確認停在「設定 → 其他」畫面。");
        }
        let text = format!("停止（{stop_key}）");
        if btn(Kind::Danger, Icon::Stop, &text).width(ui.available_width()).show(ui, true).clicked() {
            engine::request_stop();
        }
    }

    // ------------------------------------------------------------ 清單

    fn list(&mut self, ui: &mut Ui, items: &[Item], pending: usize) {
        let busy = engine::busy();
        theme::panel(ui, |ui| {
            theme::heading(ui, "清單", |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                // 由右往左排，所以倒著放
                for s in [Status::Unknown, Status::LikelyFail, Status::LikelyOk, Status::Pending] {
                    let n = items.iter().filter(|i| i.status == s).count();
                    if n > 0 {
                        let (icon, color) = status_style(s);
                        ui.label(RichText::new(n.to_string()).size(14.0).color(color)).on_hover_text(s.label());
                        theme::icon_label(ui, icon, 15.0, color);
                        ui.add_space(8.0);
                    }
                }
            });
            if items.is_empty() {
                let h = (ui.available_height() - 20.0).clamp(110.0, 220.0);
                ui.allocate_ui_with_layout(vec2(ui.available_width(), h), Layout::top_down(Align::Center), |ui| {
                    ui.set_min_height(h);
                    ui.add_space(h / 2.0 - 42.0);
                    theme::icon_label(ui, Icon::Paste, 28.0, theme::MUTED);
                    ui.label(RichText::new("還沒有兌換碼").size(15.0));
                    ui.label(small("貼上後會列在這裡，處理結果也會存檔。"));
                });
                return;
            }
            let mut remove = None;
            egui::Frame::none().fill(theme::BG).stroke(egui::Stroke::new(1.0_f32, theme::LINE)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let h = (ui.available_height() - 66.0).max(104.0);
                egui::ScrollArea::vertical().id_salt("codes").auto_shrink([false, true]).max_height(h).show_rows(
                    ui,
                    ROW_H,
                    items.len(),
                    |ui, rows| {
                        for i in &items[rows] {
                            if code_row(ui, i, !busy) {
                                remove = Some(i.code.clone());
                            }
                        }
                    },
                );
            });
            if let Some(code) = remove {
                save_result(engine::retain(|i| i.code != code));
            }
            ui.add_space(2.0);
            self.list_actions(ui, busy, items.len(), pending);
        });
    }

    fn list_actions(&mut self, ui: &mut Ui, busy: bool, total: usize, pending: usize) {
        let done = total - pending;
        if let Some(c) = self.confirm_clear.filter(|_| !busy) {
            let text = match c {
                Clear::Done => format!("確定清除 {done} 筆已處理"),
                Clear::All => format!("確定清空全部 {total} 筆"),
            };
            ui.horizontal_wrapped(|ui| {
                if btn(Kind::Danger, Icon::Close, &text).show(ui, true).clicked() {
                    self.confirm_clear = None;
                    save_result(engine::retain(|i| c == Clear::Done && i.status == Status::Pending));
                }
                if btn(Kind::Line, Icon::Back, "取消").show(ui, true).clicked() {
                    self.confirm_clear = None;
                }
            });
            return;
        }
        ui.horizontal(|ui| {
            if btn(Kind::Line, Icon::Copy, "複製未處理").show(ui, pending > 0).clicked() {
                ui.output_mut(|o| o.copied_text = engine::codes(Which::Pending).join("\n"));
                notify(Level::Ok, format!("已複製 {pending} 筆未處理的兌換碼"), "");
            }
            if btn(Kind::Line, Icon::Export, "匯出已處理").show(ui, done > 0).clicked() {
                export(false);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let id = ui.make_persistent_id("more");
                let more = icon_btn(Icon::More, "更多").show(ui, true);
                if more.clicked() {
                    ui.memory_mut(|m| m.toggle_popup(id));
                }
                if !ui.memory(|m| m.is_popup_open(id)) {
                    return;
                }
                // 往左上展開，不會超出視窗右緣
                let menu = egui::Area::new(id)
                    .order(egui::Order::Foreground)
                    .pivot(egui::Align2::RIGHT_BOTTOM)
                    .fixed_pos(more.rect.right_top() - vec2(0.0, 6.0))
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.set_width(190.0);
                            ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                                if ui.add_enabled(done > 0, egui::Button::new("只匯出可能成功的")).clicked() {
                                    export(true);
                                }
                                if ui.button("開啟截圖與紀錄資料夾").clicked() {
                                    let _ = std::process::Command::new("explorer").arg(config::data_dir()).spawn();
                                }
                                if ui.add_enabled(!busy && done > 0, egui::Button::new("清除已處理…")).clicked() {
                                    self.confirm_clear = Some(Clear::Done);
                                }
                                if ui.add_enabled(!busy, egui::Button::new("全部清空…")).clicked() {
                                    self.confirm_clear = Some(Clear::All);
                                }
                            });
                        });
                    });
                let clicked = ui.input(|i| i.pointer.any_click()) || menu.response.clicked();
                if !more.clicked() && (clicked || ui.input(|i| i.key_pressed(egui::Key::Escape))) {
                    ui.memory_mut(|m| m.close_popup());
                }
            });
        });
    }

    // ------------------------------------------------------------ 設定頁

    fn settings_page(&mut self, ui: &mut Ui) {
        self.notice(ui);
        let busy = engine::busy();
        if busy {
            hint(ui, "執行中不能修改設定。");
        }
        ui.add_enabled_ui(!busy, |ui| {
            theme::panel(ui, |ui| {
                theme::heading(ui, "快捷鍵", |_| {});
                for (label, field) in [("開始兌換", Field::Start), ("緊急停止", Field::Stop)] {
                    setting(ui, label, |ui| self.hotkey_button(ui, field));
                }
                hint(ui, "可用 F1–F24 / Numpad0–9 / Insert / Delete / Home / PageUp / PageDown / Pause / ScrollLock，可搭配 Ctrl / Alt / Shift。");
            });
            theme::panel(ui, |ui| {
                theme::heading(ui, "輸入方式", |_| {});
                self.input_settings(ui);
            });
            theme::panel(ui, |ui| {
                theme::heading(ui, "定位", |_| {});
                hint(ui, "每次開始都會自動找到按鈕，平常不用校準。\n開始時說找不到位置，再按「校準位置」；還是不行就用「手動校準」。");
                self.calibration(ui);
                ui.horizontal_wrapped(|ui| {
                    if btn(Kind::Line, Icon::Pointer, "手動校準").show(ui, true).on_hover_text("在遊戲裡依提示點 4 個位置").clicked() {
                        engine::calibrate(true);
                    }
                    if btn(Kind::Line, Icon::Eye, "測試辨識").show(ui, true).on_hover_text("只看畫面，不會點擊").clicked() {
                        engine::test_recognition();
                    }
                    if btn(Kind::Line, Icon::Refresh, "還原預設").show(ui, self.applied.calibration.is_some()).clicked() {
                        self.draft.reset_calibration();
                    }
                });
            });
            theme::panel(ui, |ui| {
                theme::heading(ui, "進階", |ui| {
                    ui.label(small("平常不用改"));
                });
                self.advanced(ui);
            });
        });
        theme::panel(ui, |ui| {
            theme::heading(ui, "紀錄", |_| {});
            let lines = engine::logs();
            if lines.is_empty() {
                hint(ui, "還沒有紀錄。");
            }
            egui::ScrollArea::vertical().id_salt("log").max_height(180.0).auto_shrink([false, true]).stick_to_bottom(true).show(
                ui,
                |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for l in lines {
                        ui.add(egui::Label::new(RichText::new(l).size(13.0)).wrap());
                    }
                },
            );
        });
        hint(ui, format!("{TITLE} v{VERSION}　{}", if win::is_admin() { "系統管理員" } else { "非系統管理員" }));
        hint(ui, format!("資料夾：{}", config::data_dir().display()));
    }

    fn hotkey_button(&mut self, ui: &mut Ui, field: Field) {
        let active = self.capturing == Some(field);
        let value = match field {
            Field::Start => &self.draft.hotkeys.start,
            Field::Stop => &self.draft.hotkeys.stop,
        };
        let text = if active {
            RichText::new("請按下按鍵（Esc 取消）").color(theme::WARN)
        } else {
            strong(value.as_str(), 15.0)
        };
        if ui.add(egui::Button::new(text).min_size(vec2(200.0, 34.0))).on_hover_text("點一下後按下想用的鍵").clicked() {
            if active {
                engine::cancel_capture();
                self.capturing = None;
            } else {
                engine::start_capture();
                self.capturing = Some(field);
            }
        }
    }

    fn input_settings(&mut self, ui: &mut Ui) {
        let d = &mut self.draft.input;
        let mode = |m| match m {
            TypeMode::Clipboard => "剪貼簿貼上",
            TypeMode::Unicode => "逐字輸入（備用）",
        };
        let confirm = |m| match m {
            ConfirmMode::Click => "滑鼠點「確認（确认）」",
            ConfirmMode::Space => "按空白鍵",
            ConfirmMode::Enter => "按 Enter",
        };
        setting(ui, "填入兌換碼", |ui| {
            egui::ComboBox::from_id_salt("type_mode").selected_text(mode(d.type_mode)).show_ui(ui, |ui| {
                for m in [TypeMode::Clipboard, TypeMode::Unicode] {
                    ui.selectable_value(&mut d.type_mode, m, mode(m));
                }
            });
        });
        setting(ui, "確認方式", |ui| {
            egui::ComboBox::from_id_salt("confirm").selected_text(confirm(d.confirm)).show_ui(ui, |ui| {
                for m in [ConfirmMode::Click, ConfirmMode::Space, ConfirmMode::Enter] {
                    ui.selectable_value(&mut d.confirm, m, confirm(m));
                }
            });
        });
        if d.confirm == ConfirmMode::Space {
            hint(ui, "輸入框有焦點時，空白鍵可能只會打出空白。");
        }
        ui.checkbox(&mut d.screenshots, "每個碼存一張確認後的截圖");
        ui.checkbox(&mut d.check_typed, "輸入框沒有變化就停止，不按確認");
    }

    fn advanced(&mut self, ui: &mut Ui) {
        let Config { delays: d, detect: t, input, .. } = &mut self.draft;
        egui::CollapsingHeader::new("等待時間").show(ui, |ui| {
            for (label, v, tip) in [
                ("兌換間隔", &mut d.interval_ms, "處理完一個碼到開始下一個之間"),
                ("等結果", &mut d.result_ms, "確認後過了這段時間仍在兌換視窗，就標成可能失敗"),
                ("截圖時機", &mut d.shot_ms, "確認後多久拍下失敗提示"),
                ("等兌換視窗", &mut d.dialog_timeout_ms, "點 >> 後最多等多久"),
                ("點輸入框後", &mut d.focus_ms, "等輸入框取得焦點"),
                ("輸入後", &mut d.after_type_ms, "等文字顯示出來再按確認"),
                ("移動滑鼠後", &mut d.move_ms, "滑鼠移到位置後多久才按下"),
                ("左鍵按住", &mut d.hold_ms, "按下到放開"),
                ("等回到設定", &mut d.return_ms, "每次點空白處後最多等多久"),
                ("逐字間隔", &mut d.char_ms, "只用於逐字輸入"),
            ] {
                setting(ui, label, |ui| {
                    ui.add(egui::DragValue::new(v).range(0..=60_000).speed(10).suffix(" ms")).on_hover_text(tip);
                });
            }
            setting(ui, "點空白處上限", |ui| {
                ui.add(egui::DragValue::new(&mut d.return_tries).range(1..=20).suffix(" 次")).on_hover_text("超過就停止");
            });
            setting(ui, "額外 Backspace", |ui| {
                ui.add(egui::DragValue::new(&mut input.clear_backspaces).range(0..=100).suffix(" 次"))
                    .on_hover_text("清空輸入框時，全選刪除後再多按幾次");
            });
            if btn(Kind::Line, Icon::Refresh, "還原預設時間").show(ui, true).clicked() {
                *d = Delays::default();
            }
        });
        egui::CollapsingHeader::new("辨識門檻").show(ui, |ui| {
            hint(ui, "先按「測試辨識」看量到的數值，再決定要不要改。");
            for (label, v, max, speed, tip) in [
                ("空白處明亮下限", &mut t.blank_bright_min, 255.0, 1.0, "設定畫面約 220"),
                ("空白處變暗上限", &mut t.blank_dark_max, 255.0, 1.0, "兌換視窗約 62"),
                ("頂部列亮度上限", &mut t.bar_dark_max, 255.0, 1.0, "約 18–29"),
                (">> 對比下限", &mut t.button_contrast, 255.0, 0.5, "約 24–30"),
                ("開關深淺比上限", &mut t.toggle_ratio_max, 1.0, 0.01, "約 0.55"),
                ("輸入框對比下限", &mut t.input_contrast, 255.0, 0.5, "約 23"),
                ("按鍵圖示對比下限", &mut t.keycap_contrast, 255.0, 1.0, "約 111"),
                ("輸入變化下限 %", &mut t.typed_percent, 100.0, 0.05, "輸入框內有變化的像素比例"),
            ] {
                setting(ui, label, |ui| {
                    ui.add(egui::DragValue::new(v).range(0.0..=max).speed(speed).max_decimals(2));
                    ui.label(small(tip));
                });
            }
            if btn(Kind::Line, Icon::Refresh, "還原預設門檻").show(ui, true).clicked() {
                *t = Detect::default();
            }
        });
    }
}

const ROW_H: f32 = 48.0;

/// 一列兌換碼；回傳是否按了移除
fn code_row(ui: &mut Ui, i: &Item, can_remove: bool) -> bool {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w, ROW_H), egui::Sense::hover());
    if resp.contains_pointer() {
        ui.painter().rect_filled(r, 0.0, theme::PANEL_2);
    }
    ui.painter().hline(r.x_range(), r.bottom() - 0.5, egui::Stroke::new(1.0_f32, theme::LINE));
    let mut removed = false;
    let inner = r.shrink2(vec2(10.0, 0.0));
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(inner).layout(Layout::right_to_left(Align::Center)), |ui| {
        removed = icon_btn(Icon::Close, "從清單移除").show(ui, can_remove).clicked();
        let (icon, color) = status_style(i.status);
        ui.label(RichText::new(i.status.label()).size(14.0).color(color));
        theme::icon_label(ui, icon, 17.0, color);
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let sub = [i.time.as_str(), i.note.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("　");
            ui.add_space(if sub.is_empty() { 14.0 } else { 5.0 });
            ui.add(egui::Label::new(RichText::new(&i.code).monospace().size(15.0)).truncate());
            if !sub.is_empty() {
                ui.add(egui::Label::new(small(sub)).truncate());
            }
        });
    });
    removed
}

/// 一列設定：左邊名稱、右邊控制項；太窄時自動換行
fn setting(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.allocate_ui_with_layout(vec2(116.0, 34.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(116.0);
            ui.label(label);
        });
        add(ui);
    });
}

fn save_result(r: Result<(), String>) {
    if let Err(e) = r {
        notify(Level::Error, "清單沒有存檔", format!("{e}。請把程式放在可以寫入的資料夾。"));
    }
}

fn export(only_ok: bool) {
    match engine::export(only_ok) {
        Ok((path, n)) => notify(Level::Ok, format!("已匯出 {n} 筆"), format!("在網頁按「匯入已兌換」，選這個檔案：{path}")),
        Err(e) => notify(Level::Warn, "沒有匯出", e),
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_capture();
        let margin = |y: f32| egui::Frame::none().fill(theme::BG).inner_margin(egui::Margin::symmetric(16.0, y));
        egui::TopBottomPanel::top("top").frame(margin(10.0)).show(ctx, |ui| self.top_bar(ui));
        egui::CentralPanel::default().frame(margin(12.0)).show(ctx, |ui| {
            egui::ScrollArea::vertical().id_salt(self.tab == Tab::Redeem).auto_shrink([false, false]).show(ui, |ui| {
                match self.tab {
                    Tab::Redeem => self.redeem_page(ui),
                    Tab::Settings => self.settings_page(ui),
                }
            });
        });
        self.apply_changes(ctx);
        ctx.request_repaint_after(Duration::from_millis(if self.capturing.is_some() { 100 } else { 300 }));
    }

    /// 關閉視窗時若還在執行：先停止並等它放開按鍵、還原剪貼簿
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        engine::request_stop();
        for _ in 0..100 {
            if !engine::busy() {
                break;
            }
            win::sleep_ms(20);
        }
    }
}

pub fn viewport() -> egui::ViewportBuilder {
    const N: usize = 64;
    let icon = egui::IconData { rgba: crate::icon_shape::app_icon_rgba(N), width: N as u32, height: N as u32 };
    egui::ViewportBuilder::default()
        .with_title(format!("{TITLE} v{VERSION} - 兌換碼自動兌換"))
        .with_inner_size([520.0, 700.0])
        .with_min_inner_size([420.0, 480.0])
        .with_icon(icon)
}

pub fn run() -> Result<(), String> {
    let options = eframe::NativeOptions { viewport: viewport(), ..Default::default() };
    eframe::run_native(TITLE, options, Box::new(|cc| Ok(Box::new(create(cc)))))
        .map_err(|e| format!("無法開啟視窗：{e}"))
}

pub fn create(cc: &eframe::CreationContext) -> App {
    theme::setup(&cc.egui_ctx);
    let ctx = cc.egui_ctx.clone();
    engine::set_repaint(move || ctx.request_repaint());
    App::default()
}
