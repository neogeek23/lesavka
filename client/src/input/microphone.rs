// client/src/input/microphone.rs
use anyhow::{Context, Result, bail};
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use lesavka_common::lesavka::AudioPacket;
use shell_escape::unix::escape;
#[cfg(not(coverage))]
use std::sync::atomic::{AtomicU64, Ordering};
use std::{
    collections::VecDeque,
    path::{Path as StdPath, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering as AtomicOrdering},
    },
    thread,
    time::Duration,
};
use tracing::{debug, warn};
#[cfg(not(coverage))]
use tracing::{error, info, trace};

const MIC_GAIN_ENV: &str = "LESAVKA_MIC_GAIN";
const MIC_GAIN_CONTROL_ENV: &str = "LESAVKA_MIC_GAIN_CONTROL";
const MIC_LEVEL_TAP_ENV: &str = "LESAVKA_UPLINK_MIC_LEVEL";
const MIC_PULSE_BUFFER_TIME_ENV: &str = "LESAVKA_MIC_PULSE_BUFFER_TIME_US";
const MIC_PULSE_LATENCY_TIME_ENV: &str = "LESAVKA_MIC_PULSE_LATENCY_TIME_US";
const MIC_PACKET_TARGET_DURATION_ENV: &str = "LESAVKA_MIC_PACKET_TARGET_US";
const REQUIRE_EXPLICIT_MEDIA_SOURCES_ENV: &str = "LESAVKA_REQUIRE_EXPLICIT_MEDIA_SOURCES";
const MIC_SAMPLE_RATE: u64 = 48_000;
const MIC_CHANNELS: usize = 2;
const MIC_SAMPLE_BYTES: usize = std::mem::size_of::<i16>();
const DEFAULT_MIC_PULSE_BUFFER_TIME_US: u64 = 40_000;
const DEFAULT_MIC_PULSE_LATENCY_TIME_US: u64 = 10_000;
const DEFAULT_MIC_PACKET_TARGET_DURATION_US: u64 = 20_000;
const MIC_MAIN_QUEUE_MAX_BUFFERS: u32 = 8;
const MIC_MAIN_QUEUE_MAX_TIME_NS: u64 = 80_000_000;
const MIC_APPSINK_MAX_BUFFERS: u32 = 8;

pub struct MicrophoneCapture {
    #[allow(dead_code)] // kept alive to hold PLAYING state
    pipeline: gst::Pipeline,
    sink: gst_app::AppSink,
    level_tap_running: Option<Arc<AtomicBool>>,
    pts_rebaser: crate::live_capture_clock::DurationPacedSourcePtsRebaser,
    pending_packets: Mutex<VecDeque<AudioPacket>>,
}

impl MicrophoneCapture {
    pub fn new() -> Result<Self> {
        Self::new_with_source_and_env(None, true)
    }

    pub fn new_with_source(source_override: Option<&str>) -> Result<Self> {
        Self::new_with_source_and_env(source_override, true)
    }

    pub fn new_default_source() -> Result<Self> {
        Self::new_with_source_and_env(None, false)
    }

    fn new_with_source_and_env(
        source_override: Option<&str>,
        allow_env_source: bool,
    ) -> Result<Self> {
        gst::init().ok(); // idempotent

        /* preferred path: pipewiresrc; fallback: pulsesrc ----------------*/
        let selected_source = source_override.map(str::to_string).or_else(|| {
            allow_env_source
                .then(|| std::env::var("LESAVKA_MIC_SOURCE").ok())
                .flatten()
        });
        let source_desc = match selected_source {
            Some(s) if !s.is_empty() => match Self::resolve_source_desc(&s) {
                Some(desc) => desc,
                None => {
                    if explicit_media_sources_required() {
                        bail!(
                            "requested mic '{s}' was not found; refusing to use default because {REQUIRE_EXPLICIT_MEDIA_SOURCES_ENV}=1"
                        );
                    }
                    warn!("🎤 requested mic '{s}' not found; using default");
                    Self::default_source_desc()
                }
            },
            _ => Self::default_source_desc(),
        };
        debug!("🎤 source: {source_desc}");
        let gain = mic_gain_from_env();
        let level_tap_path = mic_level_tap_path();
        let desc = microphone_pipeline_desc(&source_desc, gain, level_tap_path.is_some());

        let pipeline: gst::Pipeline = gst::parse::launch(&desc)?.downcast().expect("pipeline");
        let sink: gst_app::AppSink = pipeline.by_name("asink").unwrap().downcast().unwrap();
        let volume = pipeline
            .by_name("mic_input_gain")
            .context("missing mic_input_gain volume")?;

        #[cfg(not(coverage))]
        {
            /* ─── bus for diagnostics ───────────────────────────────────────*/
            let bus = pipeline.bus().unwrap();
            std::thread::spawn(move || {
                use gst::MessageView::*;
                for msg in bus.iter_timed(gst::ClockTime::NONE) {
                    match msg.view() {
                        StateChanged(s)
                            if s.current() == gst::State::Playing
                                && msg.src().map(|s| s.is::<gst::Pipeline>()).unwrap_or(false) =>
                        {
                            info!("🎤 mic pipeline ▶️")
                        }
                        Error(e) => error!(
                            "🎤💥 mic: {} ({})",
                            e.error(),
                            e.debug().unwrap_or_default()
                        ),
                        Warning(w) => warn!(
                            "🎤⚠️ mic: {} ({})",
                            w.error(),
                            w.debug().unwrap_or_default()
                        ),
                        _ => {}
                    }
                }
            });
        }

        if let Err(err) = pipeline.set_state(gst::State::Playing) {
            let _ = pipeline.set_state(gst::State::Null);
            return Err(err).context("start mic pipeline");
        }
        maybe_spawn_mic_gain_control(volume);
        let level_tap_running = if let Some(path) = level_tap_path {
            let level_sink = pipeline
                .by_name("level_sink")
                .context("missing microphone level tap appsink")?
                .downcast::<gst_app::AppSink>()
                .expect("microphone level tap appsink");
            Some(spawn_mic_level_tap(level_sink, path))
        } else {
            None
        };

        Ok(Self {
            pipeline,
            sink,
            level_tap_running,
            pts_rebaser: crate::live_capture_clock::DurationPacedSourcePtsRebaser::default(),
            pending_packets: Mutex::default(),
        })
    }

    /// Blocking pull; call from an async wrapper
    pub fn pull(&self) -> Option<AudioPacket> {
        if let Some(packet) = self.pending_packets.lock().ok()?.pop_front() {
            return Some(packet);
        }
        match self.sink.pull_sample() {
            Ok(sample) => {
                let buf = sample.buffer().unwrap();
                let map = buf.map_readable().unwrap();
                let source_pts_us = buf.pts().map(|ts| ts.nseconds() / 1_000);
                let packet_duration_us = buffer_duration_us(buf, map.len());
                let timing = self.pts_rebaser.rebase_with_packet_duration(
                    source_pts_us,
                    packet_duration_us,
                    crate::live_capture_clock::upstream_source_lag_cap(),
                );
                if timing.lag_clamped {
                    log_microphone_stale_source_drop(timing, map.len());
                    return None;
                }
                let pts = timing.packet_pts_us;
                let target_bytes = mic_packet_target_bytes();
                let mut packets = split_audio_sample(pts, map.as_slice(), target_bytes);
                let packet_count = packets.len();
                let first_packet = packets.pop_front();
                #[cfg(not(coverage))]
                {
                    static CNT: AtomicU64 = AtomicU64::new(0);
                    let n = CNT.fetch_add(1, Ordering::Relaxed);
                    if crate::live_capture_clock::upstream_timing_trace_enabled()
                        && (n < 10 || n.is_multiple_of(300))
                    {
                        info!(
                            packet_index = n,
                            source_pts_us = timing.source_pts_us.unwrap_or_default(),
                            source_base_us = timing.source_base_us.unwrap_or_default(),
                            capture_base_us = timing.capture_base_us.unwrap_or_default(),
                            capture_now_us = timing.capture_now_us,
                            packet_pts_us = timing.packet_pts_us,
                            pull_path_delay_us =
                                timing.capture_now_us as i128 - timing.packet_pts_us as i128,
                            used_source_pts = timing.used_source_pts,
                            lag_clamped = timing.lag_clamped,
                            lead_clamped = timing.lead_clamped,
                            bytes = map.len(),
                            packet_duration_us,
                            split_packets = packet_count,
                            target_packet_bytes = target_bytes,
                            "🎤 upstream microphone timing sample"
                        );
                    }
                    if n < 10 || n.is_multiple_of(300) {
                        trace!(
                            "🎤⇧ cli sample#{n} {} bytes -> {} packet(s)",
                            map.len(),
                            packet_count
                        );
                    }
                }
                if !packets.is_empty()
                    && let Ok(mut pending) = self.pending_packets.lock()
                {
                    pending.extend(packets);
                }
                first_packet
            }
            Err(_) => None,
        }
    }

    /// Resolve launcher-selected mic names while preserving Pulse catalog routing.
    fn resolve_source_desc(fragment: &str) -> Option<String> {
        if looks_like_pulse_source_name(fragment)
            && let Some(full) = Self::pulse_source_by_substr(fragment)
        {
            return Some(Self::pulse_source_desc(Some(&full)));
        }
        if Self::pipewire_source_available()
            && let Some(full) = Self::pipewire_source_by_substr(fragment)
        {
            return Some(Self::pipewire_source_desc(Some(&full)));
        }
        Self::pulse_source_by_substr(fragment).map(|full| Self::pulse_source_desc(Some(&full)))
    }

    fn pipewire_source_available() -> bool {
        #[cfg(coverage)]
        if std::env::var("LESAVKA_MIC_DISABLE_PIPEWIRE").is_ok() {
            return false;
        }
        gst::ElementFactory::find("pipewiresrc").is_some()
    }

    fn pipewire_source_desc(source: Option<&str>) -> String {
        match source {
            Some(source) if !source.trim().is_empty() => {
                format!(
                    "pipewiresrc target-object={} do-timestamp=true",
                    escape(source.to_string().into())
                )
            }
            _ => "pipewiresrc do-timestamp=true".to_string(),
        }
    }

    fn pulse_source_desc(source: Option<&str>) -> String {
        let buffer_time_us = mic_pulse_buffer_time_us();
        let latency_time_us = mic_pulse_latency_time_us().min(buffer_time_us);
        match source {
            Some(source) if !source.trim().is_empty() => {
                format!(
                    "pulsesrc device={} do-timestamp=true buffer-time={buffer_time_us} latency-time={latency_time_us}",
                    escape(source.to_string().into())
                )
            }
            _ => {
                format!(
                    "pulsesrc do-timestamp=true buffer-time={buffer_time_us} latency-time={latency_time_us}"
                )
            }
        }
    }

    fn pipewire_source_by_substr(fragment: &str) -> Option<String> {
        let out = std::process::Command::new("pw-dump").output().ok()?;
        let list = serde_json::from_slice::<serde_json::Value>(&out.stdout).ok()?;
        let objects = list.as_array()?;
        objects.iter().find_map(|object| {
            let props = object.get("info")?.get("props")?.as_object()?;
            if props.get("media.class")?.as_str()? != "Audio/Source" {
                return None;
            }
            let name = props
                .get("node.name")
                .or_else(|| props.get("node.nick"))?
                .as_str()?;
            if name.contains(fragment) && !name.ends_with(".monitor") {
                Some(name.to_owned())
            } else {
                None
            }
        })
    }

    fn pulse_source_by_substr(fragment: &str) -> Option<String> {
        use std::process::Command;
        let out = Command::new("pactl")
            .args(["list", "short", "sources"])
            .output()
            .ok()?;
        let list = String::from_utf8_lossy(&out.stdout);
        list.lines().find_map(|ln| {
            let mut cols = ln.split_whitespace();
            let _id = cols.next()?;
            let name = cols.next()?; // column #1
            if name.contains(fragment) {
                Some(name.to_owned())
            } else {
                None
            }
        })
    }

    fn default_source_desc() -> String {
        #[cfg(coverage)]
        if let Ok(source) = std::env::var("LESAVKA_MIC_TEST_SOURCE_DESC")
            && !source.trim().is_empty()
        {
            return source;
        }
        if Self::pipewire_source_available() {
            return Self::pipewire_source_desc(None);
        }
        Self::pulse_source_desc(None)
    }
}

fn mic_level_tap_path() -> Option<PathBuf> {
    std::env::var(MIC_LEVEL_TAP_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn microphone_pipeline_desc(source_desc: &str, gain: f64, level_tap_enabled: bool) -> String {
    let gain = format_mic_gain_for_gst(gain);
    if level_tap_enabled {
        format!(
            "{source_desc} ! \
             audioconvert ! audioresample ! \
             audio/x-raw,format=S16LE,channels={MIC_CHANNELS},rate={MIC_SAMPLE_RATE} ! \
             volume name=mic_input_gain volume={gain} ! \
             tee name=t \
             t. ! queue max-size-buffers={MIC_MAIN_QUEUE_MAX_BUFFERS} max-size-time={MIC_MAIN_QUEUE_MAX_TIME_NS} leaky=downstream ! \
                  audio/x-raw,format=S16LE,channels={MIC_CHANNELS},rate={MIC_SAMPLE_RATE} ! \
                  appsink name=asink emit-signals=true max-buffers={MIC_APPSINK_MAX_BUFFERS} drop=true \
             t. ! queue max-size-buffers=8 leaky=downstream ! \
                  audio/x-raw,format=S16LE,channels={MIC_CHANNELS},rate={MIC_SAMPLE_RATE} ! \
                  appsink name=level_sink emit-signals=false sync=false max-buffers=8 drop=true"
        )
    } else {
        format!(
            "{source_desc} ! \
             audioconvert ! audioresample ! \
             audio/x-raw,format=S16LE,channels={MIC_CHANNELS},rate={MIC_SAMPLE_RATE} ! \
             volume name=mic_input_gain volume={gain} ! \
             queue max-size-buffers={MIC_MAIN_QUEUE_MAX_BUFFERS} max-size-time={MIC_MAIN_QUEUE_MAX_TIME_NS} leaky=downstream ! \
             appsink name=asink emit-signals=true max-buffers={MIC_APPSINK_MAX_BUFFERS} drop=true"
        )
    }
}

fn buffer_duration_us(buf: &gst::BufferRef, bytes: usize) -> u64 {
    let payload_duration_us = pcm_payload_duration_us(bytes);
    buf.duration()
        .map(|ts| ts.nseconds() / 1_000)
        .filter(|duration_us| duration_matches_pcm_payload(*duration_us, payload_duration_us))
        .unwrap_or(payload_duration_us)
        .max(1)
}

fn pcm_payload_duration_us(bytes: usize) -> u64 {
    let bytes_per_frame = MIC_CHANNELS * MIC_SAMPLE_BYTES;
    let frames = bytes / bytes_per_frame.max(1);
    ((frames as u128 * 1_000_000u128) / MIC_SAMPLE_RATE as u128).min(u64::MAX as u128) as u64
}

#[cfg(not(coverage))]
fn log_microphone_stale_source_drop(
    timing: crate::live_capture_clock::RebasedSourcePts,
    bytes: usize,
) {
    static MIC_STALE_SOURCE_DROPS: AtomicU64 = AtomicU64::new(0);
    let drop_index = MIC_STALE_SOURCE_DROPS.fetch_add(1, Ordering::Relaxed);
    if drop_index < 10 || drop_index.is_multiple_of(300) {
        warn!(
            drop_index,
            bytes,
            source_pts_us = timing.source_pts_us.unwrap_or_default(),
            capture_now_us = timing.capture_now_us,
            packet_pts_us = timing.packet_pts_us,
            "🎤 dropping stale microphone source buffer before bundled uplink"
        );
    }
}

#[cfg(coverage)]
fn log_microphone_stale_source_drop(
    _timing: crate::live_capture_clock::RebasedSourcePts,
    _bytes: usize,
) {
}

fn split_audio_sample(base_pts_us: u64, data: &[u8], target_bytes: usize) -> VecDeque<AudioPacket> {
    let frame_bytes = (MIC_CHANNELS * MIC_SAMPLE_BYTES).max(1);
    let target_bytes = frame_aligned_packet_bytes(target_bytes.max(frame_bytes));
    let mut packets = VecDeque::new();
    let mut offset = 0usize;
    while offset < data.len() {
        let remaining = data.len() - offset;
        let mut take = remaining.min(target_bytes);
        if remaining > take {
            take -= take % frame_bytes;
            if take == 0 {
                take = frame_bytes.min(remaining);
            }
        }
        let end = offset.saturating_add(take).min(data.len());
        if end == offset {
            break;
        }
        packets.push_back(AudioPacket {
            id: 0,
            pts: base_pts_us.saturating_add(pcm_payload_duration_us(offset)),
            data: data[offset..end].to_vec(),
            ..Default::default()
        });
        offset = end;
    }
    packets
}

fn mic_packet_target_bytes() -> usize {
    let frame_bytes = MIC_CHANNELS * MIC_SAMPLE_BYTES;
    let target_us = mic_packet_target_duration_us().clamp(1_000, 100_000);
    let frames = ((MIC_SAMPLE_RATE as u128 * target_us as u128) / 1_000_000u128)
        .max(1)
        .min(usize::MAX as u128) as usize;
    frame_aligned_packet_bytes(frames.saturating_mul(frame_bytes))
}

fn frame_aligned_packet_bytes(bytes: usize) -> usize {
    let frame_bytes = (MIC_CHANNELS * MIC_SAMPLE_BYTES).max(1);
    ((bytes / frame_bytes).max(1)).saturating_mul(frame_bytes)
}

/// Rejects bogus capture timestamps before they can poison mic PTS rebasing.
fn duration_matches_pcm_payload(reported_us: u64, payload_us: u64) -> bool {
    if reported_us == 0 {
        return false;
    }
    if payload_us <= 1 {
        return true;
    }
    let lower = (payload_us / 8).max(1);
    let upper = payload_us.saturating_mul(8);
    reported_us >= lower && reported_us <= upper
}

fn mic_pulse_buffer_time_us() -> u64 {
    positive_u64_env(MIC_PULSE_BUFFER_TIME_ENV, DEFAULT_MIC_PULSE_BUFFER_TIME_US)
}

fn mic_pulse_latency_time_us() -> u64 {
    positive_u64_env(
        MIC_PULSE_LATENCY_TIME_ENV,
        DEFAULT_MIC_PULSE_LATENCY_TIME_US,
    )
}

fn mic_packet_target_duration_us() -> u64 {
    positive_u64_env(
        MIC_PACKET_TARGET_DURATION_ENV,
        DEFAULT_MIC_PACKET_TARGET_DURATION_US,
    )
}

fn positive_u64_env(name: &str, default_value: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default_value)
}

fn explicit_media_sources_required() -> bool {
    bool_env_enabled(REQUIRE_EXPLICIT_MEDIA_SOURCES_ENV)
}

fn bool_env_enabled(name: &str) -> bool {
    std::env::var(name).ok().is_some_and(|value| {
        let value = value.trim();
        value == "1"
            || value.eq_ignore_ascii_case("true")
            || value.eq_ignore_ascii_case("yes")
            || value.eq_ignore_ascii_case("on")
    })
}

/// Detect launcher catalog names that should be opened through Pulse directly.
fn looks_like_pulse_source_name(source: &str) -> bool {
    let source = source.trim();
    source.starts_with("alsa_input.")
        || source.starts_with("bluez_input.")
        || source.starts_with("input.")
}

fn mic_gain_from_env() -> f64 {
    std::env::var(MIC_GAIN_ENV)
        .ok()
        .and_then(|raw| parse_mic_gain(&raw))
        .unwrap_or(1.0)
}

fn parse_mic_gain(raw: &str) -> Option<f64> {
    let value = raw.split_ascii_whitespace().next()?.parse::<f64>().ok()?;
    value.is_finite().then_some(clamp_mic_gain(value))
}

fn clamp_mic_gain(value: f64) -> f64 {
    value.clamp(0.0, 4.0)
}

fn format_mic_gain_for_gst(gain: f64) -> String {
    format!("{:.3}", clamp_mic_gain(gain))
}

fn maybe_spawn_mic_gain_control(volume: gst::Element) {
    let Ok(path) = std::env::var(MIC_GAIN_CONTROL_ENV) else {
        return;
    };
    let path = std::path::PathBuf::from(path);
    thread::spawn(move || {
        let mut last_gain = None;
        loop {
            if let Some(gain) = read_mic_gain_control(&path)
                && last_gain != Some(gain)
            {
                volume.set_property("volume", gain);
                last_gain = Some(gain);
                tracing::info!("🎤 mic gain set to {gain:.2}x");
            }
            thread::sleep(Duration::from_millis(100));
        }
    });
}

fn spawn_mic_level_tap(sink: gst_app::AppSink, path: PathBuf) -> Arc<AtomicBool> {
    let running = Arc::new(AtomicBool::new(true));
    let thread_running = Arc::clone(&running);
    thread::spawn(move || {
        while thread_running.load(AtomicOrdering::Acquire) {
            if let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_mseconds(250))
                && let Some(buffer) = sample.buffer()
                && let Ok(map) = buffer.map_readable()
            {
                let level = pcm_peak_fraction(map.as_slice());
                if let Err(err) = write_mic_level_tap(&path, level) {
                    tracing::debug!("🎤 local uplink level tap write failed: {err:#}");
                }
            }
        }
    });
    running
}

fn pcm_peak_fraction(bytes: &[u8]) -> f64 {
    let peak = bytes
        .chunks_exact(2)
        .map(|chunk| i16::from_le_bytes([chunk[0], chunk[1]]).unsigned_abs() as f64)
        .fold(0.0, f64::max);
    (peak / i16::MAX as f64).clamp(0.0, 1.0)
}

fn write_mic_level_tap(path: &StdPath, level: f64) -> Result<()> {
    let tmp_path = path.with_extension("tmp");
    std::fs::write(&tmp_path, format!("{level:.6}\n"))
        .with_context(|| format!("writing {}", tmp_path.display()))?;
    std::fs::rename(&tmp_path, path).with_context(|| format!("publishing {}", path.display()))?;
    Ok(())
}

fn read_mic_gain_control(path: &StdPath) -> Option<f64> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| parse_mic_gain(&raw))
}

impl Drop for MicrophoneCapture {
    fn drop(&mut self) {
        if let Some(running) = &self.level_tap_running {
            running.store(false, AtomicOrdering::Release);
        }
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MIC_CHANNELS, MIC_SAMPLE_BYTES, MIC_SAMPLE_RATE, buffer_duration_us,
        mic_packet_target_bytes, pcm_payload_duration_us, split_audio_sample,
    };
    use gstreamer as gst;

    fn buffer_with_duration(size: usize, duration: Option<gst::ClockTime>) -> gst::Buffer {
        gst::init().ok();
        let mut buffer = gst::Buffer::with_size(size).expect("test buffer");
        buffer
            .get_mut()
            .expect("test buffer should be uniquely owned")
            .set_duration(duration);
        buffer
    }

    #[test]
    fn mic_payload_duration_uses_pcm_frame_count() {
        let ten_ms_bytes = (MIC_SAMPLE_RATE as usize / 100) * MIC_CHANNELS * MIC_SAMPLE_BYTES;

        assert_eq!(pcm_payload_duration_us(ten_ms_bytes), 10_000);
    }

    #[test]
    fn zero_reported_duration_falls_back_to_pcm_payload_duration() {
        let bytes = 1_024 * MIC_CHANNELS * MIC_SAMPLE_BYTES;
        let buffer = buffer_with_duration(bytes, Some(gst::ClockTime::ZERO));

        assert_eq!(buffer_duration_us(buffer.as_ref(), bytes), 21_333);
    }

    #[test]
    fn implausibly_tiny_reported_duration_falls_back_to_payload_duration() {
        let bytes = 1_024 * MIC_CHANNELS * MIC_SAMPLE_BYTES;
        let buffer = buffer_with_duration(bytes, Some(gst::ClockTime::from_useconds(1)));

        assert_eq!(buffer_duration_us(buffer.as_ref(), bytes), 21_333);
    }

    #[test]
    fn plausible_reported_duration_is_preserved() {
        let bytes = 1_024 * MIC_CHANNELS * MIC_SAMPLE_BYTES;
        let buffer = buffer_with_duration(bytes, Some(gst::ClockTime::from_useconds(20_000)));

        assert_eq!(buffer_duration_us(buffer.as_ref(), bytes), 20_000);
    }

    #[test]
    fn oversized_microphone_samples_split_into_live_sized_packets() {
        let bytes_per_frame = MIC_CHANNELS * MIC_SAMPLE_BYTES;
        let hundred_ms_bytes = (MIC_SAMPLE_RATE as usize / 10) * bytes_per_frame;
        let data = vec![7_u8; hundred_ms_bytes];

        let packets = split_audio_sample(1_000_000, &data, mic_packet_target_bytes());

        assert_eq!(packets.len(), 5);
        assert!(packets.iter().all(|packet| packet.id == 0));
        assert!(packets.iter().all(|packet| packet.data.len() == 3_840));
        assert_eq!(packets.front().map(|packet| packet.pts), Some(1_000_000));
        assert_eq!(packets.get(1).map(|packet| packet.pts), Some(1_020_000));
        assert_eq!(packets.back().map(|packet| packet.pts), Some(1_080_000));
    }

    #[test]
    fn trailing_microphone_packet_keeps_remaining_bytes() {
        let bytes_per_frame = MIC_CHANNELS * MIC_SAMPLE_BYTES;
        let forty_five_ms_bytes = ((MIC_SAMPLE_RATE as usize * 45) / 1_000) * bytes_per_frame;
        let data = vec![9_u8; forty_five_ms_bytes];

        let packets = split_audio_sample(5_000, &data, mic_packet_target_bytes());

        assert_eq!(packets.len(), 3);
        assert_eq!(packets[0].data.len(), 3_840);
        assert_eq!(packets[1].data.len(), 3_840);
        assert_eq!(packets[2].data.len(), 960);
        assert_eq!(packets[2].pts, 45_000);
    }
}
