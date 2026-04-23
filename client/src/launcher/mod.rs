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
pub const LAUNCHER_CLIPBOARD_CONTROL_ENV: &str = "LESAVKA_LAUNCHER_CLIPBOARD_CONTROL";
pub const DEFAULT_LAUNCHER_CLIPBOARD_CONTROL_PATH: &str = "/tmp/lesavka-launcher-clipboard.control";
pub const LAUNCHER_PARENT_PID_ENV: &str = "LESAVKA_LAUNCHER_PARENT_PID";
pub const LAUNCHER_PARENT_START_TICKS_ENV: &str = "LESAVKA_LAUNCHER_PARENT_START_TICKS";
pub const REMOTE_INPUT_FAILSAFE_SECONDS_ENV: &str = "LESAVKA_INPUT_REMOTE_FAILSAFE_SECS";
pub const DEFAULT_REMOTE_INPUT_FAILSAFE_SECONDS: &str = "0";

#[derive(Clone, Debug, Eq, PartialEq)]
struct LauncherParentProcess {
    pid: u32,
    start_ticks: Option<String>,
}

/// Start a safe watchdog in relay children so launcher crashes do not leak streams.
#[cfg(not(coverage))]
pub fn start_launcher_child_parent_watchdog_from_env() {
    let Some(parent) = launcher_parent_process_from_env() else {
        return;
    };

    if !launcher_parent_process_matches(&parent) {
        eprintln!("[launcher-watchdog] launcher parent is already gone; exiting relay child");
        std::process::exit(0);
    }

    let spawn_result = std::thread::Builder::new()
        .name("launcher-parent-watchdog".to_string())
        .spawn(move || {
            loop {
                std::thread::sleep(std::time::Duration::from_millis(500));
                if !launcher_parent_process_matches(&parent) {
                    eprintln!(
                        "[launcher-watchdog] launcher parent disappeared; exiting relay child"
                    );
                    std::process::exit(0);
                }
            }
        });

    if let Err(err) = spawn_result {
        eprintln!("[launcher-watchdog] failed to start parent watchdog: {err}");
    }
}

/// Coverage-safe watchdog entrypoint; the live version can call `process::exit`.
#[cfg(coverage)]
pub fn start_launcher_child_parent_watchdog_from_env() {
    let _ = launcher_parent_process_from_env();
}

#[must_use]
pub(crate) fn launcher_parent_start_ticks() -> Option<String> {
    process_start_ticks(std::process::id())
}

#[must_use]
fn launcher_parent_process_from_env() -> Option<LauncherParentProcess> {
    let pid = std::env::var(LAUNCHER_PARENT_PID_ENV)
        .ok()?
        .trim()
        .parse::<u32>()
        .ok()?;
    let start_ticks = std::env::var(LAUNCHER_PARENT_START_TICKS_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    Some(LauncherParentProcess { pid, start_ticks })
}

#[must_use]
fn launcher_parent_process_matches(parent: &LauncherParentProcess) -> bool {
    let Some(current_start_ticks) = process_start_ticks(parent.pid) else {
        return false;
    };
    parent
        .start_ticks
        .as_deref()
        .is_none_or(|expected| expected == current_start_ticks)
}

#[must_use]
fn process_start_ticks(pid: u32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    proc_stat_start_ticks(&stat)
}

#[must_use]
fn proc_stat_start_ticks(stat: &str) -> Option<String> {
    let after_name = stat.rsplit_once(") ")?.1;
    after_name
        .split_whitespace()
        .nth(19)
        .map(ToString::to_string)
}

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
    envs.insert("LESAVKA_CLIPBOARD_DELAY_MS".to_string(), "18".to_string());
    envs.insert(
        REMOTE_INPUT_FAILSAFE_SECONDS_ENV.to_string(),
        std::env::var(REMOTE_INPUT_FAILSAFE_SECONDS_ENV)
            .ok()
            .filter(|value| value.trim().parse::<u64>().is_ok())
            .unwrap_or_else(|| DEFAULT_REMOTE_INPUT_FAILSAFE_SECONDS.to_string()),
    );
    envs.insert(
        "LESAVKA_AUDIO_GAIN".to_string(),
        state.audio_gain_env_value(),
    );
    envs.insert("LESAVKA_MIC_GAIN".to_string(), state.mic_gain_env_value());
    if matches!(state.view_mode, ViewMode::Unified) {
        envs.insert("LESAVKA_DISABLE_VIDEO_RENDER".to_string(), "1".to_string());
    }
    if state.channels.camera
        && let Some(camera) = state.devices.camera.as_ref()
    {
        envs.insert("LESAVKA_CAM_SOURCE".to_string(), camera.clone());
        if let Some(mode) = state.camera_quality {
            envs.insert("LESAVKA_CAM_WIDTH".to_string(), mode.width.to_string());
            envs.insert("LESAVKA_CAM_HEIGHT".to_string(), mode.height.to_string());
            envs.insert("LESAVKA_CAM_FPS".to_string(), mode.fps.to_string());
            envs.insert(
                "LESAVKA_CAM_H264_KBIT".to_string(),
                mode.h264_bitrate_kbit().to_string(),
            );
        }
    } else {
        envs.insert("LESAVKA_CAM_DISABLE".to_string(), "1".to_string());
    }
    if state.channels.microphone
        && let Some(microphone) = state.devices.microphone.as_ref()
    {
        envs.insert("LESAVKA_MIC_SOURCE".to_string(), microphone.clone());
    } else {
        envs.insert("LESAVKA_MIC_DISABLE".to_string(), "1".to_string());
    }
    if state.channels.audio
        && let Some(speaker) = state.devices.speaker.as_ref()
    {
        envs.insert("LESAVKA_AUDIO_SINK".to_string(), speaker.clone());
    } else {
        envs.insert("LESAVKA_AUDIO_DISABLE".to_string(), "1".to_string());
    }
    if let Some(keyboard) = state.devices.keyboard.as_ref() {
        envs.insert("LESAVKA_KEYBOARD_DEVICE".to_string(), keyboard.clone());
    }
    if let Some(mouse) = state.devices.mouse.as_ref() {
        envs.insert("LESAVKA_MOUSE_DEVICE".to_string(), mouse.clone());
    }
    for key in [
        "LESAVKA_PASTE_KEY",
        "LESAVKA_PASTE_KEY_FILE",
        "LESAVKA_PASTE_RPC",
        "LESAVKA_PASTE_MAX",
        "LESAVKA_PASTE_DELAY_MS",
        "LESAVKA_CLIPBOARD_CMD",
        "LESAVKA_CLIPBOARD_TIMEOUT_MS",
    ] {
        if let Ok(value) = std::env::var(key)
            && !value.trim().is_empty()
        {
            envs.insert(key.to_string(), value);
        }
    }
    envs
}

pub fn launcher_focus_signal_path() -> PathBuf {
    std::env::var(LAUNCHER_FOCUS_SIGNAL_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(DEFAULT_LAUNCHER_FOCUS_SIGNAL_PATH))
}

pub fn launcher_clipboard_control_path() -> PathBuf {
    std::env::var(LAUNCHER_CLIPBOARD_CONTROL_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(DEFAULT_LAUNCHER_CLIPBOARD_CONTROL_PATH))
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
    use serial_test::serial;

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
    #[serial]
    fn resolve_server_addr_falls_back_to_env_before_default() {
        temp_env::with_var("LESAVKA_SERVER_ADDR", Some("http://env:50051"), || {
            let args = vec!["--launcher".to_string()];
            assert_eq!(resolve_server_addr(&args), "http://env:50051");
        });
    }

    #[test]
    #[serial]
    fn launcher_ipc_paths_have_stable_defaults_and_env_overrides() {
        temp_env::with_vars(
            [
                (LAUNCHER_FOCUS_SIGNAL_ENV, None::<&str>),
                (LAUNCHER_CLIPBOARD_CONTROL_ENV, None::<&str>),
            ],
            || {
                assert_eq!(
                    launcher_focus_signal_path(),
                    PathBuf::from(DEFAULT_LAUNCHER_FOCUS_SIGNAL_PATH)
                );
                assert_eq!(
                    launcher_clipboard_control_path(),
                    PathBuf::from(DEFAULT_LAUNCHER_CLIPBOARD_CONTROL_PATH)
                );
            },
        );

        temp_env::with_vars(
            [
                (LAUNCHER_FOCUS_SIGNAL_ENV, Some("/tmp/focus-now")),
                (LAUNCHER_CLIPBOARD_CONTROL_ENV, Some("/tmp/clip-now")),
            ],
            || {
                assert_eq!(
                    launcher_focus_signal_path(),
                    PathBuf::from("/tmp/focus-now")
                );
                assert_eq!(
                    launcher_clipboard_control_path(),
                    PathBuf::from("/tmp/clip-now")
                );
            },
        );
    }

    #[test]
    #[serial]
    fn launcher_parent_env_parsing_is_strict_and_trims_ticks() {
        temp_env::with_vars(
            [
                (LAUNCHER_PARENT_PID_ENV, None::<&str>),
                (LAUNCHER_PARENT_START_TICKS_ENV, None::<&str>),
            ],
            || assert!(launcher_parent_process_from_env().is_none()),
        );

        temp_env::with_var(LAUNCHER_PARENT_PID_ENV, Some("not-a-pid"), || {
            assert!(launcher_parent_process_from_env().is_none());
        });

        temp_env::with_vars(
            [
                (LAUNCHER_PARENT_PID_ENV, Some("42")),
                (LAUNCHER_PARENT_START_TICKS_ENV, Some(" 123456 ")),
            ],
            || {
                let parent = launcher_parent_process_from_env().expect("parent env");
                assert_eq!(parent.pid, 42);
                assert_eq!(parent.start_ticks.as_deref(), Some("123456"));
            },
        );

        temp_env::with_vars(
            [
                (LAUNCHER_PARENT_PID_ENV, Some("42")),
                (LAUNCHER_PARENT_START_TICKS_ENV, Some("   ")),
            ],
            || {
                let parent = launcher_parent_process_from_env().expect("parent env");
                assert_eq!(parent.pid, 42);
                assert_eq!(parent.start_ticks, None);
            },
        );
    }

    #[test]
    #[serial]
    #[cfg(coverage)]
    fn launcher_parent_watchdog_stub_is_non_exiting_under_coverage() {
        temp_env::with_var(LAUNCHER_PARENT_PID_ENV, None::<&str>, || {
            start_launcher_child_parent_watchdog_from_env();
        });
    }

    #[test]
    #[serial]
    fn runtime_env_vars_emit_selected_controls() {
        temp_env::with_vars(
            [
                ("LESAVKA_PASTE_KEY", None::<&str>),
                ("LESAVKA_PASTE_KEY_FILE", None::<&str>),
                ("LESAVKA_PASTE_RPC", None::<&str>),
                ("LESAVKA_PASTE_MAX", None::<&str>),
                ("LESAVKA_PASTE_DELAY_MS", None::<&str>),
                ("LESAVKA_CLIPBOARD_CMD", None::<&str>),
                ("LESAVKA_CLIPBOARD_TIMEOUT_MS", None::<&str>),
            ],
            || {
                let mut state = LauncherState::new();
                state.set_routing(InputRouting::Local);
                state.set_view_mode(ViewMode::Unified);
                state.select_camera(Some("/dev/video0".to_string()));
                state.select_camera_quality(Some(devices::CameraMode::new(1920, 1080, 30)));
                state.select_microphone(Some("alsa_input.test".to_string()));
                state.select_speaker(Some("alsa_output.test".to_string()));
                state.set_camera_channel_enabled(true);
                state.set_microphone_channel_enabled(true);
                state.set_audio_channel_enabled(true);
                state.select_keyboard(Some("/dev/input/event10".to_string()));
                state.select_mouse(Some("/dev/input/event11".to_string()));

                let envs = runtime_env_vars(&state);
                assert_eq!(envs.get("LESAVKA_CAPTURE_REMOTE"), Some(&"0".to_string()));
                assert_eq!(envs.get("LESAVKA_VIEW_MODE"), Some(&"unified".to_string()));
                assert!(!envs.contains_key("LESAVKA_AUDIO_DISABLE"));
                assert!(!envs.contains_key("LESAVKA_MIC_DISABLE"));
                assert_eq!(
                    envs.get("LESAVKA_CLIPBOARD_DELAY_MS"),
                    Some(&"18".to_string())
                );
                assert_eq!(envs.get("LESAVKA_AUDIO_GAIN"), Some(&"2.000".to_string()));
                assert_eq!(envs.get("LESAVKA_MIC_GAIN"), Some(&"1.000".to_string()));
                assert_eq!(envs.get("LESAVKA_CAM_WIDTH"), Some(&"1920".to_string()));
                assert_eq!(envs.get("LESAVKA_CAM_HEIGHT"), Some(&"1080".to_string()));
                assert_eq!(envs.get("LESAVKA_CAM_FPS"), Some(&"30".to_string()));
                assert_eq!(
                    envs.get("LESAVKA_CAM_H264_KBIT"),
                    Some(&"12000".to_string())
                );
                assert_eq!(
                    envs.get(REMOTE_INPUT_FAILSAFE_SECONDS_ENV),
                    Some(&DEFAULT_REMOTE_INPUT_FAILSAFE_SECONDS.to_string())
                );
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
                assert_eq!(
                    envs.get("LESAVKA_KEYBOARD_DEVICE"),
                    Some(&"/dev/input/event10".to_string())
                );
                assert_eq!(
                    envs.get("LESAVKA_MOUSE_DEVICE"),
                    Some(&"/dev/input/event11".to_string())
                );
                assert!(!envs.contains_key("LESAVKA_PASTE_KEY_FILE"));
            },
        );
    }

    #[test]
    #[serial]
    fn runtime_env_vars_passes_through_clipboard_transport_env() {
        temp_env::with_vars(
            [
                ("LESAVKA_PASTE_KEY_FILE", Some("/tmp/paste-key")),
                ("LESAVKA_PASTE_RPC", Some("1")),
                ("LESAVKA_CLIPBOARD_CMD", Some("cat /tmp/secret")),
            ],
            || {
                let state = LauncherState::new();
                let envs = runtime_env_vars(&state);
                assert_eq!(
                    envs.get("LESAVKA_PASTE_KEY_FILE"),
                    Some(&"/tmp/paste-key".to_string())
                );
                assert_eq!(envs.get("LESAVKA_PASTE_RPC"), Some(&"1".to_string()));
                assert_eq!(
                    envs.get("LESAVKA_CLIPBOARD_CMD"),
                    Some(&"cat /tmp/secret".to_string())
                );
            },
        );
    }

    #[test]
    #[serial]
    fn runtime_env_vars_passes_through_remote_failsafe_launch_option() {
        temp_env::with_var(REMOTE_INPUT_FAILSAFE_SECONDS_ENV, Some("60"), || {
            let state = LauncherState::new();
            let envs = runtime_env_vars(&state);
            assert_eq!(
                envs.get(REMOTE_INPUT_FAILSAFE_SECONDS_ENV),
                Some(&"60".to_string())
            );
        });
    }

    #[test]
    #[serial]
    fn runtime_env_vars_keeps_remote_failsafe_disabled_for_invalid_launch_option() {
        temp_env::with_var(REMOTE_INPUT_FAILSAFE_SECONDS_ENV, Some("later"), || {
            let state = LauncherState::new();
            let envs = runtime_env_vars(&state);
            assert_eq!(
                envs.get(REMOTE_INPUT_FAILSAFE_SECONDS_ENV),
                Some(&DEFAULT_REMOTE_INPUT_FAILSAFE_SECONDS.to_string())
            );
        });
    }

    #[test]
    fn runtime_env_vars_do_not_disable_breakout_video_windows() {
        let mut state = LauncherState::new();
        state.set_view_mode(ViewMode::Breakout);

        let envs = runtime_env_vars(&state);
        assert!(!envs.contains_key("LESAVKA_DISABLE_VIDEO_RENDER"));
    }

    #[test]
    fn runtime_env_vars_disable_enabled_channels_without_real_devices() {
        let mut state = LauncherState::new();
        state.select_microphone(Some("auto".to_string()));
        state.select_speaker(Some("auto".to_string()));
        state.set_microphone_channel_enabled(true);

        let envs = runtime_env_vars(&state);
        assert_eq!(envs.get("LESAVKA_MIC_DISABLE"), Some(&"1".to_string()));
        assert!(!envs.contains_key("LESAVKA_MIC_SOURCE"));
        assert_eq!(envs.get("LESAVKA_AUDIO_DISABLE"), Some(&"1".to_string()));
        assert!(!envs.contains_key("LESAVKA_AUDIO_SINK"));
    }

    #[test]
    fn runtime_env_vars_emit_selected_audio_gain() {
        let mut state = LauncherState::new();
        state.set_audio_gain_percent(425);
        state.set_mic_gain_percent(275);

        let envs = runtime_env_vars(&state);
        assert_eq!(envs.get("LESAVKA_AUDIO_GAIN"), Some(&"4.250".to_string()));
        assert_eq!(envs.get("LESAVKA_MIC_GAIN"), Some(&"2.750".to_string()));
    }

    #[test]
    fn runtime_env_vars_use_channel_toggles_for_media_inclusion() {
        let mut state = LauncherState::new();

        let envs = runtime_env_vars(&state);
        assert_eq!(envs.get("LESAVKA_CAM_DISABLE"), Some(&"1".to_string()));
        assert_eq!(envs.get("LESAVKA_MIC_DISABLE"), Some(&"1".to_string()));
        assert_eq!(envs.get("LESAVKA_AUDIO_DISABLE"), Some(&"1".to_string()));

        state.select_camera(Some("/dev/video0".to_string()));
        state.select_microphone(Some("alsa_input.usb".to_string()));
        state.select_speaker(Some("alsa_output.usb".to_string()));
        state.set_camera_channel_enabled(true);
        state.set_microphone_channel_enabled(true);
        let envs = runtime_env_vars(&state);
        assert!(!envs.contains_key("LESAVKA_CAM_DISABLE"));
        assert!(!envs.contains_key("LESAVKA_MIC_DISABLE"));
        assert!(!envs.contains_key("LESAVKA_AUDIO_DISABLE"));

        state.set_audio_channel_enabled(false);
        let envs = runtime_env_vars(&state);
        assert_eq!(envs.get("LESAVKA_AUDIO_DISABLE"), Some(&"1".to_string()));
    }

    #[test]
    fn runtime_env_vars_disable_uplink_media_when_unstaged() {
        let state = LauncherState::new();

        let envs = runtime_env_vars(&state);
        assert_eq!(envs.get("LESAVKA_CAM_DISABLE"), Some(&"1".to_string()));
        assert_eq!(envs.get("LESAVKA_MIC_DISABLE"), Some(&"1".to_string()));
        assert!(!envs.contains_key("LESAVKA_CAM_SOURCE"));
        assert!(!envs.contains_key("LESAVKA_MIC_SOURCE"));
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

    #[test]
    fn proc_stat_start_ticks_handles_process_names_with_spaces() {
        let stat = "1234 (lesavka client) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 424242 21";

        assert_eq!(proc_stat_start_ticks(stat).as_deref(), Some("424242"));
        assert_eq!(proc_stat_start_ticks("missing-parens"), None);
    }

    #[test]
    fn launcher_parent_start_ticks_is_available_for_current_process() {
        assert!(launcher_parent_start_ticks().is_some());

        let parent = LauncherParentProcess {
            pid: std::process::id(),
            start_ticks: launcher_parent_start_ticks(),
        };
        assert!(launcher_parent_process_matches(&parent));

        let mismatched = LauncherParentProcess {
            pid: std::process::id(),
            start_ticks: Some("definitely-not-current".to_string()),
        };
        assert!(!launcher_parent_process_matches(&mismatched));

        let missing = LauncherParentProcess {
            pid: u32::MAX,
            start_ticks: None,
        };
        assert!(!launcher_parent_process_matches(&missing));
    }
}
