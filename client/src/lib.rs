// client/src/lib.rs

#![forbid(unsafe_code)]

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const BUILD_ID: &str = env!("LESAVKA_GIT_SHA");
pub const FULL_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "+", env!("LESAVKA_GIT_SHA"));

pub mod app;
mod app_support;
pub mod handshake;
pub mod input;
pub mod launcher;
pub mod layout;
pub mod output;
pub mod paste;
pub(crate) mod video_support;

pub use app::LesavkaClientApp;
