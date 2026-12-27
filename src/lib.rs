//! RedeemHelper：在《燕雲十六聲》自己的帳號裡逐一輸入兌換碼。

pub mod app;
pub mod codes;
pub mod config;
pub mod engine;
pub mod flow;
pub mod hotkey;
mod icon_shape;
pub mod screen;
pub mod theme;
pub mod win;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const TITLE: &str = "RedeemHelper";
