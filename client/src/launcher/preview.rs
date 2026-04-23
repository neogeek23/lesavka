// Live eye preview transport, rendering, and telemetry for the launcher.
include!("preview/preview_core.rs");
include!("preview/feed_state.rs");
include!("preview/feed_runtime.rs");
include!("preview/status_pipeline.rs");
include!("preview/frame_telemetry.rs");

#[cfg(test)]
#[path = "tests/preview.rs"]
mod tests;
