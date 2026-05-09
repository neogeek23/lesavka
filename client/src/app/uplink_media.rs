include!("uplink_media/webcam_media_loop.rs");

include!("uplink_media/voice_loop.rs");

include!("uplink_media/camera_loop.rs");

include!("uplink_media/media_source_requirements.rs");

include!("uplink_media/video_keyframes.rs");

include!("uplink_media/bundled_media_queue.rs");

include!("uplink_media/uplink_queue_metadata.rs");

include!("uplink_media/drop_logging.rs");

#[cfg(test)]
#[path = "uplink_media/tests/mod.rs"]
mod uplink_timing_tests;
