//! Contract tests for launcher-owned relay process lifetime.
//!
//! Scope: static guardrails around launcher runtime process management.
//! Targets: `client/src/launcher/ui_runtime.rs`.
//! Why: the launcher is the owner of the live relay. If it crashes, audio,
//! video, and input streams must not keep running as leaked child processes.

const UI_RUNTIME_SRC: &str = include_str!("../../client/src/launcher/ui_runtime.rs");
const UI_SRC: &str = include_str!("../../client/src/launcher/ui.rs");
const LAUNCHER_MOD_SRC: &str = include_str!("../../client/src/launcher/mod.rs");
const MAIN_SRC: &str = include_str!("../../client/src/main.rs");

#[test]
fn relay_child_gets_parent_identity_from_launcher() {
    assert!(UI_RUNTIME_SRC.contains("\"LESAVKA_LAUNCHER_PARENT_PID\""));
    assert!(UI_RUNTIME_SRC.contains("std::process::id().to_string()"));
    assert!(UI_RUNTIME_SRC.contains("LESAVKA_LAUNCHER_PARENT_START_TICKS"));
    assert!(UI_RUNTIME_SRC.contains("launcher_parent_start_ticks()"));
}

#[test]
fn relay_child_starts_safe_parent_watchdog_on_boot() {
    assert!(MAIN_SRC.contains("launcher::start_launcher_child_parent_watchdog_from_env();"));
    assert!(LAUNCHER_MOD_SRC.contains("start_launcher_child_parent_watchdog_from_env"));
    assert!(LAUNCHER_MOD_SRC.contains("launcher-parent-watchdog"));
    assert!(LAUNCHER_MOD_SRC.contains("std::process::exit(0);"));
    assert!(LAUNCHER_MOD_SRC.contains("proc_stat_start_ticks"));
}

#[test]
fn relay_address_entry_is_locked_while_relay_is_live() {
    assert!(UI_RUNTIME_SRC.contains("widgets.server_entry.set_sensitive(!relay_live);"));
    assert!(
        UI_RUNTIME_SRC.contains(
            ".camera_combo\n        .set_sensitive(!relay_live && state.channels.camera);"
        )
    );
    assert!(UI_RUNTIME_SRC.contains(
        ".microphone_combo\n        .set_sensitive(!relay_live && state.channels.microphone);"
    ));
    assert!(
        UI_RUNTIME_SRC.contains(
            ".speaker_combo\n        .set_sensitive(!relay_live && state.channels.audio);"
        )
    );
    assert!(UI_RUNTIME_SRC.contains("widgets.keyboard_combo.set_sensitive(!relay_live);"));
    assert!(UI_RUNTIME_SRC.contains("widgets.mouse_combo.set_sensitive(!relay_live);"));
    assert!(UI_RUNTIME_SRC.contains("widgets.camera_channel_toggle.set_sensitive(!relay_live);"));
    assert!(
        UI_RUNTIME_SRC.contains("widgets.microphone_channel_toggle.set_sensitive(!relay_live);")
    );
    assert!(UI_RUNTIME_SRC.contains("widgets.audio_channel_toggle.set_sensitive(!relay_live);"));
    assert!(UI_RUNTIME_SRC.contains("\"Connect\""));
    assert!(UI_RUNTIME_SRC.contains("\"Disconnect\""));
}

#[test]
fn audio_gain_slider_callback_never_panics_on_refresh_reentry() {
    assert!(UI_SRC.contains("fn apply_audio_gain_change("));
    assert!(UI_SRC.contains("fn apply_mic_gain_change("));
    assert!(UI_SRC.contains("state.try_borrow_mut()"));
    assert!(UI_SRC.contains("return false;"));
    assert!(UI_SRC.contains("glib::idle_add_local_once"));
    assert!(!UI_SRC.contains("let mut state = state.borrow_mut();\n                        if state.audio_gain_percent == percent"));
}

#[test]
fn live_power_probe_failures_do_not_flip_relay_state_red() {
    assert!(UI_SRC.contains("PowerMessage::Refresh(Err(err))"));
    assert!(UI_SRC.contains("let relay_live = child_proc.borrow().is_some()"));
    assert!(UI_SRC.contains("if relay_live"));
    assert!(UI_SRC.contains("state.set_server_available(true);"));
    assert!(UI_SRC.contains("if !state.capture_power.available"));
}
