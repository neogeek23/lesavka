// Launcher diagnostics snapshots, summaries, and operator recommendations.
include!("diagnostics/diagnostics_models.rs");
include!("diagnostics/snapshot_report.rs");
include!("diagnostics/snapshot_report_text.rs");
include!("diagnostics/recommendations.rs");

#[cfg(test)]
#[path = "tests/diagnostics.rs"]
mod tests;
