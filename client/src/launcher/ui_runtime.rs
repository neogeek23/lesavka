// Runtime helpers that keep launcher widgets synchronized with relay state.
include!("ui_runtime/status_refresh.rs");
include!("ui_runtime/display_popouts.rs");
include!("ui_runtime/status_details.rs");
include!("ui_runtime/control_paths.rs");
include!("ui_runtime/process_logs.rs");
include!("ui_runtime/report_popouts.rs");
include!("ui_runtime/log_filtering.rs");

#[cfg(test)]
#[path = "tests/ui_runtime.rs"]
mod tests;
