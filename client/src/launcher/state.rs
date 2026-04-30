// Launcher state model, selection normalization, and media profile choices.
include!("state/selection_models.rs");
include!("state/launcher_state_impl.rs");
include!("state/launcher_status_line.rs");
include!("state/profile_helpers.rs");

#[cfg(test)]
#[path = "tests/state.rs"]
mod tests;
