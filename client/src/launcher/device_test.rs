// Local device staging previews and loopback tests for launcher-selected media devices.
include!("device_test/controller.rs");
include!("device_test/local_preview.rs");
include!("device_test/pipeline_helpers.rs");

#[cfg(test)]
#[path = "tests/device_test.rs"]
mod tests;
