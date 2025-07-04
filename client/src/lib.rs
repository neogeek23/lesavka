// client/src/lib.rs

#![forbid(unsafe_code)]

pub mod app;
pub mod input;
pub mod output;
pub mod layout;
pub mod handshake;

pub use app::LesavkaClientApp;
