pub mod devices;
pub mod diagnostics;
pub mod state;

mod clipboard;
#[cfg(not(coverage))]
mod device_test;
#[cfg(not(coverage))]
mod power;
#[cfg(not(coverage))]
mod preview;
mod ui;
#[cfg(not(coverage))]
mod ui_components;
#[cfg(not(coverage))]
mod ui_runtime;

use std::{collections::BTreeMap, path::PathBuf};

use crate::app_support::DEFAULT_SERVER_ADDR;
use anyhow::Result;

pub use diagnostics::{DiagnosticsLog, PerformanceSample, SnapshotReport, quality_probe_command};
pub use state::{CapturePowerStatus, DeviceSelection, InputRouting, LauncherState, ViewMode};

pub const LAUNCHER_FOCUS_SIGNAL_ENV: &str = "LESAVKA_LAUNCHER_FOCUS_SIGNAL";
pub const DEFAULT_LAUNCHER_FOCUS_SIGNAL_PATH: &str = "/tmp/lesavka-launcher-focus.signal";

pub fn maybe_run_launcher(args: &[String]) -> Result<bool> {
    if should_run_launcher(args) {
        let server_addr = resolve_server_addr(args);
        ui::run_gui_launcher(server_addr)?;
        return Ok(true);
    }
    Ok(false)
}

/// Decides when to present the GUI launcher instead of direct session startup.
fn should_run_launcher(args: &[String]) -> bool {
    !args.iter().any(|arg| arg == "--no-launcher")
}

pub fn runtime_env_vars(state: &LauncherState) -> BTreeMap<String, String> {
    let mut envs = BTreeMap::new();
    envs.insert(
        "LESAVKA_CAPTURE_REMOTE".to_string(),
        state.routing.as_env().to_string(),
    );
    envs.insert(
        "LESAVKA_VIEW_MODE".to_string(),
        state.view_mode.as_env().to_string(),
    );
    if matches!(state.view_mode, ViewMode::Unified) {
        envs.insert("LESAVKA_DISABLE_VIDEO_RENDER".to_string(), "1".to_string());
    }
    if let Some(camera) = state.devices.camera.as_ref() {
        envs.insert("LESAVKA_CAM_SOURCE".to_string(), camera.clone());
    }
    if let Some(microphone) = state.devices.microphone.as_ref() {
        envs.insert("LESAVKA_MIC_SOURCE".to_string(), microphone.clone());
    }
    if let Some(speaker) = state.devices.speaker.as_ref() {
        envs.insert("LESAVKA_AUDIO_SINK".to_string(), speaker.clone());
    }
    envs
}

pub fn launcher_focus_signal_path() -> PathBuf {
    std::env::var(LAUNCHER_FOCUS_SIGNAL_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(DEFAULT_LAUNCHER_FOCUS_SIGNAL_PATH))
}

fn resolve_server_addr(args: &[String]) -> String {
    for window in args.windows(2) {
        if window[0] == "--server" {
            return window[1].clone();
        }
    }
    args.iter()
        .find(|arg| !arg.starts_with("--"))
        .cloned()
        .or_else(|| std::env::var("LESAVKA_SERVER_ADDR").ok())
        .unwrap_or_else(|| DEFAULT_SERVER_ADDR.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_server_addr_prefers_explicit_server_flag() {
        let args = vec![
            "--launcher".to_string(),
            "--server".to_string(),
            "http://example:50051".to_string(),
            "http://fallback:50051".to_string(),
        ];
        assert_eq!(resolve_server_addr(&args), "http://example:50051");
    }

    #[test]
    fn resolve_server_addr_uses_first_non_flag_or_default() {
        let args = vec![
            "--launcher".to_string(),
            "http://from-arg:50051".to_string(),
        ];
        assert_eq!(resolve_server_addr(&args), "http://from-arg:50051");

        let args = vec!["--launcher".to_string()];
        assert_eq!(resolve_server_addr(&args), DEFAULT_SERVER_ADDR);
    }

    #[test]
    fn runtime_env_vars_emit_selected_controls() {
        let mut state = LauncherState::new();
        state.set_routing(InputRouting::Local);
        state.set_view_mode(ViewMode::Unified);
        state.select_camera(Some("/dev/video0".to_string()));
        state.select_microphone(Some("alsa_input.test".to_string()));
        state.select_speaker(Some("alsa_output.test".to_string()));

        let envs = runtime_env_vars(&state);
        assert_eq!(envs.get("LESAVKA_CAPTURE_REMOTE"), Some(&"0".to_string()));
        assert_eq!(envs.get("LESAVKA_VIEW_MODE"), Some(&"unified".to_string()));
        assert_eq!(
            envs.get("LESAVKA_DISABLE_VIDEO_RENDER"),
            Some(&"1".to_string())
        );
        assert_eq!(
            envs.get("LESAVKA_CAM_SOURCE"),
            Some(&"/dev/video0".to_string())
        );
        assert_eq!(
            envs.get("LESAVKA_MIC_SOURCE"),
            Some(&"alsa_input.test".to_string())
        );
        assert_eq!(
            envs.get("LESAVKA_AUDIO_SINK"),
            Some(&"alsa_output.test".to_string())
        );
    }

    #[test]
    fn runtime_env_vars_do_not_disable_breakout_video_windows() {
        let mut state = LauncherState::new();
        state.set_view_mode(ViewMode::Breakout);

        let envs = runtime_env_vars(&state);
        assert!(!envs.contains_key("LESAVKA_DISABLE_VIDEO_RENDER"));
    }

    #[test]
    fn maybe_run_launcher_returns_false_with_explicit_opt_out() {
        let args = vec!["--no-launcher".to_string()];
        assert!(!maybe_run_launcher(&args).expect("launcher check"));
    }

    #[test]
    #[cfg(coverage)]
    fn maybe_run_launcher_returns_true_with_launcher_flag() {
        let args = vec!["--launcher".to_string()];
        assert!(maybe_run_launcher(&args).expect("launcher should run"));
    }

    #[test]
    #[cfg(coverage)]
    fn maybe_run_launcher_defaults_to_launcher_for_empty_args() {
        let args: Vec<String> = vec![];
        assert!(maybe_run_launcher(&args).expect("launcher should run"));
    }

    #[test]
    fn should_run_launcher_defaults_true_for_empty_args() {
        assert!(should_run_launcher(&[]));
    }

    #[test]
    fn should_run_launcher_honors_explicit_opt_out() {
        let args = vec!["--no-launcher".to_string()];
        assert!(!should_run_launcher(&args));
    }

    #[test]
    fn should_run_launcher_includes_legacy_direct_server_args() {
        let args = vec!["http://server:50051".to_string()];
        assert!(should_run_launcher(&args));
    }

    #[test]
    fn should_run_launcher_with_server_flag() {
        let args = vec!["--server".to_string(), "http://server:50051".to_string()];
        assert!(should_run_launcher(&args));
    }
}
