//! 設定檔（config.toml，放在 exe 同一個資料夾）

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::hotkey;
use crate::layout::{Calibration, Layout};

/// 遊戲畫面座標的基準大小（使用者提供的截圖），程式內一律換算成比例
pub const REF_W: f64 = 2000.0;
pub const REF_H: f64 = 1125.0;

/// 相對於遊戲視窗工作區的比例（0–1）
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub fn from_ref(x: f64, y: f64) -> Self {
        Self { x: x / REF_W, y: y / REF_H }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Config {
    pub hotkeys: Hotkeys,
    pub input: Input,
    pub delays: Delays,
    pub points: Points,
    pub detect: Detect,
    /// 自動定位沒把握時的備援。沒有校準過就沒有這一段
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calibration: Option<Calibration>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Hotkeys {
    pub start: String,
    pub stop: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TypeMode {
    /// 放進剪貼簿後按 Ctrl+V（預設）
    Clipboard,
    /// SendInput KEYEVENTF_UNICODE 逐字送
    Unicode,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ConfirmMode {
    Click,
    Space,
    Enter,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Input {
    pub type_mode: TypeMode,
    pub confirm: ConfirmMode,
    /// 輸入前額外按幾次 Backspace（Ctrl+A 全選無效時的保險）
    pub clear_backspaces: u32,
    /// 輸入後檢查輸入框真的有變化才確認
    pub check_typed: bool,
    pub screenshots: bool,
}

/// 單位都是毫秒
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Delays {
    pub move_ms: u64,
    pub hold_ms: u64,
    pub dialog_timeout_ms: u64,
    pub focus_ms: u64,
    pub char_ms: u64,
    pub after_type_ms: u64,
    pub result_ms: u64,
    pub shot_ms: u64,
    pub return_ms: u64,
    pub return_tries: u32,
    pub interval_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
/// 校準時存下的點擊位置
pub struct Points {
    pub entry: Point,
    pub input: Point,
    pub confirm: Point,
    pub blank: Point,
}

/// 畫面辨識門檻，亮度 0–255
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Detect {
    pub blank_bright_min: f64,
    pub blank_dark_max: f64,
    pub bar_dark_max: f64,
    pub button_contrast: f64,
    pub toggle_ratio_max: f64,
    pub input_contrast: f64,
    pub keycap_contrast: f64,
    pub typed_percent: f64,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self { start: "F7".into(), stop: "F8".into() }
    }
}

impl Default for Input {
    fn default() -> Self {
        Self {
            type_mode: TypeMode::Clipboard,
            confirm: ConfirmMode::Click,
            clear_backspaces: 20,
            check_typed: true,
            screenshots: true,
        }
    }
}

impl Default for Delays {
    fn default() -> Self {
        Self {
            move_ms: 60,
            hold_ms: 50,
            dialog_timeout_ms: 4000,
            focus_ms: 250,
            char_ms: 30,
            after_type_ms: 300,
            result_ms: 3000,
            shot_ms: 800,
            return_ms: 1200,
            return_tries: 6,
            interval_ms: 1500,
        }
    }
}

impl Default for Points {
    fn default() -> Self {
        Self {
            entry: Point::from_ref(1079.0, 343.0),
            input: Point::from_ref(1010.0, 571.0),
            confirm: Point::from_ref(1067.0, 737.0),
            // 右下空白：在對話框橫帶（y 363–761）下方、底部按鈕列（y≈1050）上方
            blank: Point::from_ref(1700.0, 880.0),
        }
    }
}

impl Default for Detect {
    /// 依兩張截圖實測值取中間（畫面一 / 畫面二）：空白處 220 / 62、頂部列 29 / 18、
    /// 「>>」比左邊亮 24–30、開關深淺比 0.55、輸入框比旁邊亮 23、按鍵圖示比底色亮 111
    fn default() -> Self {
        Self {
            blank_bright_min: 150.0,
            blank_dark_max: 110.0,
            bar_dark_max: 70.0,
            button_contrast: 12.0,
            toggle_ratio_max: 0.8,
            input_contrast: 9.0,
            keycap_contrast: 50.0,
            typed_percent: 0.3,
        }
    }
}

impl Config {
    /// 取消校準，點擊位置回到預設。手動校準會一併調整辨識門檻，所以也還原
    pub fn reset_calibration(&mut self) {
        if self.calibration.take().is_some_and(|c| c.manual) {
            self.detect = Detect::default();
        }
        self.points = Points::default();
    }

    /// 檢查快捷鍵與座標，並把數值限制在合理範圍
    pub fn validated(mut self) -> Result<Self, String> {
        let start = hotkey::parse_hotkey(&self.hotkeys.start).map_err(|e| format!("開始快捷鍵：{e}"))?;
        let stop = hotkey::parse_hotkey(&self.hotkeys.stop).map_err(|e| format!("停止快捷鍵：{e}"))?;
        if start.vk == stop.vk {
            return Err("開始與停止快捷鍵不能用同一個按鍵".into());
        }
        let p = &mut self.points;
        for p in [&mut p.entry, &mut p.input, &mut p.confirm, &mut p.blank] {
            if !p.x.is_finite() || !p.y.is_finite() {
                return Err("座標必須是數字".into());
            }
            p.x = p.x.clamp(0.0, 0.999);
            p.y = p.y.clamp(0.0, 0.999);
        }
        // 點擊位置只有搭配校準資料時才會用到
        if let Some(c) = &self.calibration {
            c.validate()?;
            Layout::from_calibration(c, &self.points).check_blank()?;
        }
        let d = &mut self.delays;
        for v in [
            &mut d.move_ms, &mut d.hold_ms, &mut d.dialog_timeout_ms, &mut d.focus_ms, &mut d.char_ms,
            &mut d.after_type_ms, &mut d.result_ms, &mut d.shot_ms, &mut d.return_ms, &mut d.interval_ms,
        ] {
            *v = (*v).min(60_000);
        }
        d.return_tries = d.return_tries.clamp(1, 20);
        self.input.clear_backspaces = self.input.clear_backspaces.min(100);
        if self.detect.blank_dark_max >= self.detect.blank_bright_min {
            return Err("「空白處變暗上限」必須小於「空白處明亮下限」".into());
        }
        Ok(self)
    }
}

/// exe 所在資料夾：設定、進度、截圖、紀錄都放這裡
pub fn data_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.toml")
}

pub fn parse(text: &str) -> Result<Config, String> {
    toml::from_str::<Config>(text).map_err(|e| format!("設定檔格式錯誤：{e}"))?.validated()
}

pub fn render(cfg: &Config) -> Result<String, String> {
    let body = toml::to_string(cfg).map_err(|e| format!("無法產生設定檔：{e}"))?;
    Ok(format!(
        "# RedeemHelper 設定檔。建議直接在程式視窗裡調整；手動修改請先關閉程式。\n\
         # 各項目的說明見 README。座標是遊戲畫面的比例（0–1），時間單位是毫秒。\n\n{body}"
    ))
}

pub fn load_or_create(path: &Path) -> Result<Config, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let cfg = Config::default();
            save(path, &cfg)?;
            Ok(cfg)
        }
        Err(e) => Err(format!("無法讀取設定檔 {}：{e}", path.display())),
    }
}

pub fn save(path: &Path, cfg: &Config) -> Result<(), String> {
    std::fs::write(path, render(cfg)?).map_err(|e| format!("無法寫入設定檔 {}：{e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Rows, View};

    #[test]
    fn roundtrip() {
        let mut c = Config::default();
        assert_eq!(parse(&render(&c).unwrap()).unwrap(), c);
        c.input.type_mode = TypeMode::Unicode;
        c.input.confirm = ConfirmMode::Enter;
        c.hotkeys.stop = "Ctrl+Pause".into();
        assert_eq!(parse(&render(&c).unwrap()).unwrap(), c);
    }

    #[test]
    fn partial_file_uses_defaults() {
        let c = parse("[delays]\ninterval_ms = 2000\n").unwrap();
        assert_eq!(c.delays.interval_ms, 2000);
        assert_eq!(c.delays.hold_ms, 50);
        assert_eq!(c.points, Points::default());
    }

    /// v0.1.0 產生的設定檔要能照常讀取，存回去也不會多出校準資料
    #[test]
    fn reads_v0_1_0_file() {
        let old = "[hotkeys]\nstart = \"F6\"\nstop = \"F8\"\n\n[input]\ntype_mode = \"clipboard\"\nconfirm = \"click\"\n\
            clear_backspaces = 20\ncheck_typed = true\nscreenshots = true\n\n[delays]\ninterval_ms = 1800\n\n\
            [points.entry]\nx = 0.5395\ny = 0.3048888888888889\n\n[points.blank]\nx = 0.85\ny = 0.7822222222222223\n\n\
            [detect]\nblank_bright_min = 150.0\n";
        let c = parse(old).unwrap();
        assert_eq!((c.hotkeys.start.as_str(), c.delays.interval_ms), ("F6", 1800));
        assert_eq!(c.points, Points::default());
        assert_eq!(c.calibration, None);
        assert!(!render(&c).unwrap().contains("calibration"));
    }

    #[test]
    fn calibration_roundtrip_and_reset() {
        let v = View::from_pixels(0.96, 0.0, 3.0, (1920, 1200));
        let mut c = Config {
            calibration: Some(Calibration { width: 1920, height: 1200, time: "12-28 14:00".into(), manual: true, rows: Rows::Two, home: v, dialog: v }),
            ..Config::default()
        };
        c.points = Layout::new(Rows::Two, v, v).points;
        c.detect.button_contrast = 6.0;
        assert_eq!(parse(&render(&c).unwrap()).unwrap(), c);
        c.reset_calibration();
        assert_eq!(c, Config::default());
    }

    #[test]
    fn rejects_unsafe_values() {
        assert!(parse("[hotkeys]\nstart = \"F8\"\n").is_err());
        assert!(parse("[detect]\nblank_dark_max = 200.0\n").is_err());
        // 空白處改到左側設定項目、對話框橫帶、返回箭頭、客服按鈕都要拒絕
        for (x, y) in [(500.0, 880.0), (1700.0, 560.0), (1900.0, 70.0), (1850.0, 1050.0)] {
            let mut c = Config::default();
            c.calibration = Some(Calibration {
                width: 1920, height: 1080, time: String::new(), manual: true, rows: Rows::Three,
                home: View::IDENTITY, dialog: View::IDENTITY,
            });
            assert!(c.clone().validated().is_ok());
            c.points.blank = Point::from_ref(x, y);
            assert!(c.validated().is_err(), "{x},{y}");
        }
    }
}
