// server/src/lib.rs

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const BUILD_ID: &str = env!("LESAVKA_GIT_SHA");
pub const FULL_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "+", env!("LESAVKA_GIT_SHA"));

pub mod audio;
pub mod calibration;
pub mod camera;
pub mod camera_runtime;
pub mod capture_power;
pub mod gadget;
pub mod handshake;
pub(crate) mod media_timing;
pub mod paste;
pub mod runtime_support;
pub mod security;
pub mod upstream_media_runtime;
pub mod uvc_runtime;
pub mod video;
pub(crate) mod video_sinks;
pub mod video_support;
