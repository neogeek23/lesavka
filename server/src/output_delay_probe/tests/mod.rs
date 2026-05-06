use super::{
    DARK_FRAME_RGB, EVENT_COLORS, EVENT_FREQUENCIES_HZ, OutputDelayProbeTimeline, ProbeConfig,
    duration_us, probe_color_for_code, render_audio_chunk, unix_ns_from_start,
};
use crate::camera::{CameraCodec, CameraConfig, CameraOutput};
use lesavka_common::lesavka::OutputDelayProbeRequest;
use std::collections::BTreeSet;
use std::time::Duration;

#[test]
fn request_defaults_to_long_coded_server_probe() {
    let config =
        ProbeConfig::from_request(&OutputDelayProbeRequest::default()).expect("default config");

    assert_eq!(config.duration, Duration::from_secs(20));
    assert_eq!(config.warmup, Duration::from_secs(4));
    assert_eq!(config.event_count(), 16);
    assert_eq!(config.event_code_at(Duration::from_secs(4)), Some(1));
    assert_eq!(config.event_code_at(Duration::from_secs(5)), Some(2));
}

#[test]
fn event_codes_reject_unsupported_signatures() {
    let request = OutputDelayProbeRequest {
        event_width_codes: "1,17".to_string(),
        ..Default::default()
    };

    assert!(ProbeConfig::from_request(&request).is_err());
}

#[test]
fn default_probe_signatures_are_unique_for_all_coded_pairs() {
    assert_eq!(EVENT_COLORS.len(), 16);
    assert_eq!(EVENT_FREQUENCIES_HZ.len(), 16);

    let colors = EVENT_COLORS
        .iter()
        .map(|color| (color.r, color.g, color.b))
        .collect::<BTreeSet<_>>();
    let frequencies = EVENT_FREQUENCIES_HZ
        .iter()
        .map(|frequency| (*frequency * 10.0).round() as i64)
        .collect::<BTreeSet<_>>();

    assert_eq!(colors.len(), EVENT_COLORS.len());
    assert_eq!(frequencies.len(), EVENT_FREQUENCIES_HZ.len());
}

#[test]
fn audio_chunk_contains_tone_only_during_coded_pulse() {
    let config = ProbeConfig::from_request(&OutputDelayProbeRequest {
        duration_seconds: 6,
        warmup_seconds: 1,
        pulse_period_ms: 1_000,
        pulse_width_ms: 120,
        event_width_codes: "3".to_string(),
        audio_delay_us: 0,
        video_delay_us: 0,
    })
    .expect("config");

    let active = render_audio_chunk(&config, Duration::from_secs(1), 480);
    let idle = render_audio_chunk(&config, Duration::from_millis(500), 480);

    assert!(active.iter().any(|byte| *byte != 0));
    assert!(idle.iter().any(|byte| *byte != 0));
    assert!(rms_i16_le(&active) > rms_i16_le(&idle) * 10.0);
}

#[test]
fn generated_video_and_audio_share_the_same_event_schedule() {
    let config = ProbeConfig::from_request(&OutputDelayProbeRequest {
        duration_seconds: 6,
        warmup_seconds: 1,
        pulse_period_ms: 1_000,
        pulse_width_ms: 120,
        event_width_codes: "2".to_string(),
        audio_delay_us: 0,
        video_delay_us: 0,
    })
    .expect("config");
    let idle_pts = Duration::from_millis(500);
    let active_pts = Duration::from_secs(1);

    let idle_color = probe_color_for_code(config.event_code_at(idle_pts));
    let active_color = probe_color_for_code(config.event_code_at(active_pts));
    let idle_audio = render_audio_chunk(&config, idle_pts, 480);
    let active_audio = render_audio_chunk(&config, active_pts, 480);

    assert_eq!(
        (idle_color.r, idle_color.g, idle_color.b),
        (DARK_FRAME_RGB.r, DARK_FRAME_RGB.g, DARK_FRAME_RGB.b)
    );
    assert_ne!(
        (active_color.r, active_color.g, active_color.b),
        (DARK_FRAME_RGB.r, DARK_FRAME_RGB.g, DARK_FRAME_RGB.b)
    );
    assert!(rms_i16_le(&active_audio) > rms_i16_le(&idle_audio) * 10.0);
}

#[test]
fn timeline_exports_wall_clock_fields_for_freshness() {
    let config = ProbeConfig::from_request(&OutputDelayProbeRequest {
        duration_seconds: 6,
        warmup_seconds: 1,
        pulse_period_ms: 1_000,
        pulse_width_ms: 120,
        event_width_codes: "1".to_string(),
        audio_delay_us: 0,
        video_delay_us: 0,
    })
    .expect("config");
    let camera = CameraConfig {
        output: CameraOutput::Uvc,
        codec: CameraCodec::Mjpeg,
        width: 640,
        height: 480,
        fps: 20,
        hdmi: None,
    };
    let start_unix_ns = 1_700_000_000_000_000_000u128;
    let mut timeline = OutputDelayProbeTimeline::new(&config, &camera, start_unix_ns);
    let slot = config.event_slot_by_id(0);
    let video_us = duration_us(Duration::from_micros(slot.planned_start_us));
    let audio_us = video_us.saturating_add(500);

    timeline.mark_video(
        slot,
        1,
        video_us,
        unix_ns_from_start(start_unix_ns, video_us),
    );
    timeline.mark_audio(
        slot,
        1,
        audio_us,
        unix_ns_from_start(start_unix_ns, audio_us),
    );

    let json = serde_json::to_value(timeline).expect("timeline json");
    assert_eq!(
        json["injection_scope"].as_str(),
        Some("server-final-output-handoff")
    );
    assert_eq!(
        json["sink_handoff_path"].as_str(),
        Some("video CameraRelay::feed; audio Voice::push")
    );
    assert_eq!(json["client_uplink_included"].as_bool(), Some(false));
    assert_eq!(
        json["server_start_unix_ns"].as_u64(),
        Some(start_unix_ns as u64)
    );
    assert_eq!(
        json["events"][0]["video_feed_unix_ns"].as_u64(),
        Some(unix_ns_from_start(start_unix_ns, video_us) as u64)
    );
    assert_eq!(
        json["events"][0]["audio_push_unix_ns"].as_u64(),
        Some(unix_ns_from_start(start_unix_ns, audio_us) as u64)
    );
    assert_eq!(
        json["events"][0]["server_feed_delta_ms"].as_f64(),
        Some(0.5)
    );
}

fn rms_i16_le(bytes: &[u8]) -> f64 {
    let samples = bytes
        .chunks_exact(2)
        .map(|chunk| f64::from(i16::from_le_bytes([chunk[0], chunk[1]])))
        .collect::<Vec<_>>();
    let mean_square =
        samples.iter().map(|sample| sample * sample).sum::<f64>() / samples.len().max(1) as f64;
    mean_square.sqrt()
}
