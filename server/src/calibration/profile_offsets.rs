pub const FACTORY_MJPEG_AUDIO_OFFSET_US: i64 = 0;
pub const FACTORY_MJPEG_VIDEO_OFFSET_1280X720_20_US: i64 = 162_659;
pub const FACTORY_MJPEG_VIDEO_OFFSET_1280X720_30_US: i64 = 135_090;
pub const FACTORY_MJPEG_VIDEO_OFFSET_1920X1080_20_US: i64 = 160_045;
pub const FACTORY_MJPEG_VIDEO_OFFSET_1920X1080_30_US: i64 = 127_952;
pub const FACTORY_MJPEG_AUDIO_MODE_OFFSETS_US: &str =
    "1280x720@20=0,1280x720@30=0,1920x1080@20=0,1920x1080@30=0";
pub const FACTORY_MJPEG_VIDEO_MODE_OFFSETS_US: &str =
    "1280x720@20=162659,1280x720@30=135090,1920x1080@20=160045,1920x1080@30=127952";
pub const FACTORY_HEVC_AUDIO_OFFSET_US: i64 = 0;
pub const FACTORY_HEVC_VIDEO_OFFSET_1280X720_20_US: i64 = 173_852;
pub const FACTORY_HEVC_VIDEO_OFFSET_1280X720_30_US: i64 = 110_000;
pub const FACTORY_HEVC_VIDEO_OFFSET_1920X1080_20_US: i64 = 160_045;
pub const FACTORY_HEVC_VIDEO_OFFSET_1920X1080_30_US: i64 = 127_952;
pub const FACTORY_HEVC_AUDIO_MODE_OFFSETS_US: &str =
    "1280x720@20=0,1280x720@30=0,1920x1080@20=0,1920x1080@30=0";
pub const FACTORY_HEVC_VIDEO_MODE_OFFSETS_US: &str =
    "1280x720@20=173852,1280x720@30=110000,1920x1080@20=160045,1920x1080@30=127952";
// Direct UVC/UAC output-delay probes against the lab RC target showed a
// per-mode sync center for MJPEG/UVC video. This is output-path compensation,
// not a freshness buffer. The scalar fallback follows the default UVC mode.
pub const FACTORY_MJPEG_VIDEO_OFFSET_US: i64 = FACTORY_MJPEG_VIDEO_OFFSET_1280X720_30_US;
pub const FACTORY_HEVC_VIDEO_OFFSET_US: i64 = FACTORY_HEVC_VIDEO_OFFSET_1280X720_30_US;

const MJPEG_PROFILE: &str = "mjpeg";
const HEVC_PROFILE: &str = "hevc";

use super::mode_env::{env_i64, env_mode_offset_us};

/// Read a profile-specific playout offset with generic env fallback.
///
/// Inputs: normalized profile (`mjpeg` or `hevc`), media kind (`AUDIO` or
/// `VIDEO`), optional UVC mode, and stale-scalar predicate. Output: the selected
/// offset in microseconds. Why: HEVC decode adds a different server-to-RCT path,
/// so profile-specific maps must override legacy generic MJPEG-era knobs while
/// preserving compatibility for existing deployments.
pub(super) fn configured_profile_offset_us(
    profile: &str,
    media: &str,
    mode: Option<&str>,
    is_stale_scalar: impl Fn(i64) -> bool,
) -> Option<i64> {
    let profile_prefix = profile.to_ascii_uppercase();
    let profile_mode_map_name =
        format!("LESAVKA_UPSTREAM_{profile_prefix}_{media}_PLAYOUT_MODE_OFFSETS_US");
    let profile_scalar_name =
        format!("LESAVKA_UPSTREAM_{profile_prefix}_{media}_PLAYOUT_OFFSET_US");
    let generic_mode_map_name = format!("LESAVKA_UPSTREAM_{media}_PLAYOUT_MODE_OFFSETS_US");
    let generic_scalar_name = format!("LESAVKA_UPSTREAM_{media}_PLAYOUT_OFFSET_US");
    let profile_offset = mode
        .and_then(|mode| env_mode_offset_us(&profile_mode_map_name, mode))
        .or_else(|| env_i64(&profile_scalar_name).filter(|offset| !is_stale_scalar(*offset)));
    if profile_offset.is_some() {
        return profile_offset;
    }

    // Generic playout variables predate ingress profiles and were written by
    // MJPEG installs. Do not let those stale maps silently override HEVC decode
    // factory offsets; HEVC deployments can still opt in with the profile knobs.
    if profile != MJPEG_PROFILE {
        return None;
    }

    mode.and_then(|mode| env_mode_offset_us(&generic_mode_map_name, mode))
        .or_else(|| env_i64(&generic_scalar_name).filter(|offset| !is_stale_scalar(*offset)))
}

/// Resolve the active calibration profile from explicit and codec env hints.
///
/// Inputs: process environment. Output: normalized profile string. Why:
/// persisted calibration must follow the ingress codec, not just the UVC output
/// codec, because HEVC media pays decode/re-encode cost before reaching RCT.
pub(super) fn current_profile() -> String {
    std::env::var("LESAVKA_CALIBRATION_PROFILE")
        .ok()
        .and_then(|value| normalize_profile(&value))
        .or_else(|| {
            std::env::var("LESAVKA_UPLINK_CAMERA_CODEC")
                .ok()
                .and_then(|value| normalize_profile(&value))
        })
        .or_else(|| {
            std::env::var("LESAVKA_CAM_CODEC")
                .ok()
                .and_then(|value| normalize_profile(&value))
        })
        .unwrap_or_else(|| MJPEG_PROFILE.to_string())
}

/// Normalize user-facing codec spellings into calibration profile names.
///
/// Inputs: a codec/profile string. Output: `Some(profile)` for known camera
/// ingress profiles. Why: operators and install scripts use `h265`, `h.265`,
/// `mjpg`, and `jpeg` spellings interchangeably, but the stored calibration
/// profile must remain stable.
fn normalize_profile(value: &str) -> Option<String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "hevc" | "h265" | "h.265" => Some(HEVC_PROFILE.to_string()),
        "mjpeg" | "mjpg" | "jpeg" => Some(MJPEG_PROFILE.to_string()),
        _ => None,
    }
}

/// Return the factory per-mode audio offset map for a calibration profile.
///
/// Inputs: normalized profile. Output: comma-separated mode map. Why: keeping
/// audio maps profile-aware lets future decode paths diverge without changing
/// the persisted calibration schema again.
pub(super) fn factory_audio_mode_offsets_us(profile: &str) -> &'static str {
    match profile {
        HEVC_PROFILE => FACTORY_HEVC_AUDIO_MODE_OFFSETS_US,
        _ => FACTORY_MJPEG_AUDIO_MODE_OFFSETS_US,
    }
}

/// Return the factory per-mode video offset map for a calibration profile.
///
/// Inputs: normalized profile. Output: comma-separated mode map. Why: video is
/// where HEVC decode and MJPEG re-emission can shift sync, so each ingress
/// profile needs its own baked server-to-RCT center points.
pub(super) fn factory_video_mode_offsets_us(profile: &str) -> &'static str {
    match profile {
        HEVC_PROFILE => FACTORY_HEVC_VIDEO_MODE_OFFSETS_US,
        _ => FACTORY_MJPEG_VIDEO_MODE_OFFSETS_US,
    }
}

/// Return the scalar factory audio fallback for a profile.
///
/// Inputs: normalized profile. Output: audio offset in microseconds. Why:
/// callers still need a safe default when no UVC mode is visible during early
/// process startup.
pub(super) fn factory_audio_scalar_offset_us(profile: &str) -> i64 {
    match profile {
        HEVC_PROFILE => FACTORY_HEVC_AUDIO_OFFSET_US,
        _ => FACTORY_MJPEG_AUDIO_OFFSET_US,
    }
}

/// Return the scalar factory video fallback for a profile.
///
/// Inputs: normalized profile. Output: video offset in microseconds. Why:
/// profile-specific scalar defaults keep unknown-mode startup aligned with the
/// most common calibrated profile instead of silently borrowing stale MJPEG
/// values for HEVC.
pub(super) fn factory_video_scalar_offset_us(profile: &str) -> i64 {
    match profile {
        HEVC_PROFILE => FACTORY_HEVC_VIDEO_OFFSET_US,
        _ => FACTORY_MJPEG_VIDEO_OFFSET_US,
    }
}
