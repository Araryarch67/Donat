//! Donat: media downloader for 20 platforms (GPL-3.0).

pub mod cookies;
pub mod deps;
pub mod download;
pub mod files;
pub mod frames;
pub mod gui;
pub mod http;
pub mod imaging;
pub mod mcp;
pub mod model;
pub mod pdf;
pub mod platform;
pub mod profiles;
pub mod scrapers;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod scribd;
pub mod store;
pub mod tools;
pub mod upscale;
pub mod util;
#[cfg(target_os = "android")]
pub mod android;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod webview_login;
pub mod whatsapp;

pub const APP_NAME: &str = "Donat";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
