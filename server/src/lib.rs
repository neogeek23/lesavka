// server/src/lib.rs

#![cfg_attr(coverage, allow(dead_code, unused_imports, unused_variables))]

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REVISION: &str = env!("LESAVKA_GIT_SHA");
pub const BUILD_ID: &str = REVISION;

pub mod audio;
pub mod blind_healer;
pub mod calibration;
pub mod camera;
pub mod camera_runtime;
pub mod capture_power;
pub mod gadget;
pub mod handshake;
pub(crate) mod media_timing;
pub mod output_delay_probe;
pub mod paste;
pub mod runtime_support;
pub mod security;
pub mod upstream_media_runtime;
pub mod uvc_runtime;
pub mod video;
pub(crate) mod video_sinks;
pub mod video_support;
