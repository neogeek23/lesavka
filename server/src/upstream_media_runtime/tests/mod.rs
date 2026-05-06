use super::*;

/// Keeps `with_clean_offset_env` explicit because it sits on server upstream media scheduling, where timing choices directly affect lip sync.
/// Inputs are the typed parameters; output is the return value or side effect.
fn with_clean_offset_env(test: impl FnOnce()) {
    temp_env::with_vars(
        [
            ("LESAVKA_UPSTREAM_AUDIO_PLAYOUT_OFFSET_US", None::<&str>),
            ("LESAVKA_UPSTREAM_VIDEO_PLAYOUT_OFFSET_US", None::<&str>),
            (
                "LESAVKA_UPSTREAM_AUDIO_PLAYOUT_MODE_OFFSETS_US",
                None::<&str>,
            ),
            (
                "LESAVKA_UPSTREAM_VIDEO_PLAYOUT_MODE_OFFSETS_US",
                None::<&str>,
            ),
            ("LESAVKA_UVC_WIDTH", None::<&str>),
            ("LESAVKA_UVC_HEIGHT", None::<&str>),
            ("LESAVKA_UVC_FPS", None::<&str>),
            ("LESAVKA_UVC_INTERVAL", None::<&str>),
        ],
        test,
    );
}

#[test]
/// Keeps `runtime_uses_baked_mode_offsets_before_calibration_store_loads` explicit because it sits on server upstream media scheduling, where timing choices directly affect lip sync.
/// Inputs are the typed parameters; output is the return value or side effect.
fn runtime_uses_baked_mode_offsets_before_calibration_store_loads() {
    for (width, height, fps, expected_video_offset_us) in [
        ("1280", "720", "20", 162_659),
        ("1280", "720", "30", 135_090),
        ("1920", "1080", "20", 160_045),
        ("1920", "1080", "30", 127_952),
    ] {
        with_clean_offset_env(|| {
            temp_env::with_vars(
                [
                    ("LESAVKA_UVC_WIDTH", Some(width)),
                    ("LESAVKA_UVC_HEIGHT", Some(height)),
                    ("LESAVKA_UVC_FPS", Some(fps)),
                ],
                || {
                    let runtime = UpstreamMediaRuntime::new();
                    assert_eq!(
                        runtime.playout_offsets(),
                        (expected_video_offset_us, 0),
                        "{width}x{height}@{fps} should use its baked startup offset"
                    );
                },
            );
        });
    }
}

#[test]
/// Keeps `runtime_prefers_mode_offset_map_over_scalar_fallback` explicit because it sits on server upstream media scheduling, where timing choices directly affect lip sync.
/// Inputs are the typed parameters; output is the return value or side effect.
fn runtime_prefers_mode_offset_map_over_scalar_fallback() {
    with_clean_offset_env(|| {
        temp_env::with_vars(
            [
                ("LESAVKA_UVC_WIDTH", Some("1280")),
                ("LESAVKA_UVC_HEIGHT", Some("720")),
                ("LESAVKA_UVC_FPS", Some("30")),
                ("LESAVKA_UPSTREAM_VIDEO_PLAYOUT_OFFSET_US", Some("999999")),
                (
                    "LESAVKA_UPSTREAM_VIDEO_PLAYOUT_MODE_OFFSETS_US",
                    Some("1280x720@30=135090"),
                ),
            ],
            || {
                let runtime = UpstreamMediaRuntime::new();
                assert_eq!(runtime.playout_offsets(), (135_090, 0));
            },
        );
    });
}
