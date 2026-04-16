// server/src/lib.rs

pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "+", env!("LESAVKA_GIT_SHA"));

pub mod audio;
pub mod camera;
pub mod camera_runtime;
pub mod capture_power;
pub mod gadget;
pub mod handshake;
pub mod paste;
pub mod runtime_support;
pub mod uvc_runtime;
pub mod video;
pub(crate) mod video_sinks;
pub mod video_support;
