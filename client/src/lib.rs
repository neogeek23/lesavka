// client/src/lib.rs

#![forbid(unsafe_code)]

pub mod app;
mod app_support;
pub mod handshake;
pub mod input;
pub mod layout;
pub mod output;
pub mod paste;

#[cfg(test)]
mod tests;

pub use app::LesavkaClientApp;
