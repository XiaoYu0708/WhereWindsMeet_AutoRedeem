//! RedeemHelper：在《燕雲十六聲》自己的帳號裡逐一輸入兌換碼。

pub mod app;
pub mod calibrate;
pub mod codes;
pub mod config;
pub mod engine;
#[cfg(test)]
mod fake;
pub mod flow;
mod guide;
pub mod hotkey;
mod icon_shape;
pub mod layout;
pub mod locate;
pub mod screen;
pub mod theme;
pub mod win;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const TITLE: &str = "RedeemHelper";
