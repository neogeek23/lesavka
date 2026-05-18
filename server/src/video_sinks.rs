// Camera sink pipelines for UVC webcam output and HDMI capture adapters.
mod hevc_mjpeg_guard {
    include!("video_sinks/hevc_mjpeg_guard.rs");
}
include!("video_sinks/webcam_sink.rs");
include!("video_sinks/hdmi_sink.rs");
include!("video_sinks/camera_relay.rs");

#[cfg(test)]
#[path = "video_sinks/webcam_sink/tests.rs"]
mod tests;
