//! 啟動流程：權限 → 單一執行個體 → 讀設定與進度 → 監聽快捷鍵 → 開視窗

// Release 版不顯示主控台視窗
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use redeem_helper::{app, codes::Store, config, engine, win, TITLE};
use windows_sys::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};

const ELEVATED_ARG: &str = "--elevated";

fn main() {
    // manifest 已宣告；這裡再設一次，確保所有座標都是實體像素
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

    // 正常情況 manifest（requireAdministrator）已保證是管理員，這裡是 manifest 失效時的備援
    if !win::is_admin() {
        let retried = std::env::args().any(|a| a == ELEVATED_ARG);
        if retried || !win::relaunch_as_admin(ELEVATED_ARG) {
            win::message_box("這個工具必須以系統管理員身分執行，才能對遊戲送出點擊。\n請重新開啟並允許管理員權限。", TITLE, true);
        }
        return;
    }
    if !win::acquire_single_instance() {
        win::message_box("RedeemHelper 已經在執行中了。", TITLE, false);
        return;
    }
    if let Err(e) = start() {
        win::message_box(&e, TITLE, true);
    }
}

fn start() -> Result<(), String> {
    let cfg = config::load_or_create(&config::config_path())?;
    let (store, warning) = Store::load(config::data_dir().join("progress.json"))?;
    if let Some(w) = &warning {
        win::message_box(w, TITLE, true);
    }
    engine::init(cfg, store)?;
    engine::start_hotkeys()?;
    app::run()
}
