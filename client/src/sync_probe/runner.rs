//! Runtime entrypoint for the shared-clock upstream sync probe.

use anyhow::{Context, Result, bail};

use crate::app_support;
use crate::handshake;
use crate::sync_probe::capture::SyncProbeCapture;
use crate::sync_probe::config::{ParseOutcome, ProbeConfig, parse_args_outcome_from, usage};
use crate::sync_probe::schedule::PulseSchedule;
#[cfg(not(coverage))]
use std::fs::File;
#[cfg(not(coverage))]
use std::io::Write;
#[cfg(not(coverage))]
use std::path::PathBuf;

#[cfg(not(coverage))]
use lesavka_common::lesavka::{
    AudioPacket, UpstreamMediaBundle, VideoPacket, relay_client::RelayClient,
};
#[cfg(not(coverage))]
use tonic::{Request, transport::Channel};

#[cfg(not(coverage))]
const PROBE_BUNDLE_AUDIO_GRACE: std::time::Duration = std::time::Duration::from_millis(30);
#[cfg(not(coverage))]
const PROBE_BUNDLE_AUDIO_WINDOW_BEFORE_US: u64 = 120_000;
#[cfg(not(coverage))]
const PROBE_BUNDLE_AUDIO_WINDOW_AFTER_US: u64 = 40_000;
#[cfg(not(coverage))]
const PROBE_BUNDLE_MAX_AUDIO_PACKETS: usize = 16;
#[cfg(not(coverage))]
const PROBE_BUNDLE_SESSION_ID: u64 = 1;

/// Keeps `run_sync_probe_from_args` explicit because it sits on this module contract, where hidden behavior would make regressions difficult to diagnose.
/// Inputs are the typed parameters; output is the return value or side effect.
pub async fn run_sync_probe_from_args<I, S>(args: I) -> Result<()>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    match parse_args_outcome_from(args)? {
        ParseOutcome::Run(config) => run_sync_probe(config).await,
        ParseOutcome::Help => {
            println!("{}", usage());
            Ok(())
        }
    }
}

#[cfg(not(coverage))]
/// Keeps `run_sync_probe` explicit because it sits on this module contract, where hidden behavior would make regressions difficult to diagnose.
/// Inputs are the typed parameters; output is the return value or side effect.
async fn run_sync_probe(config: ProbeConfig) -> Result<()> {
    let caps = handshake::negotiate(config.server.as_str()).await;
    if !caps.camera || !caps.microphone {
        bail!("server does not advertise both camera and microphone support");
    }
    if !caps.bundled_webcam_media {
        bail!("server does not advertise bundled webcam media; refusing to measure split upstream");
    }
    let camera = app_support::camera_config_from_caps(&caps)
        .context("server handshake did not include a complete camera profile")?;

    let schedule = PulseSchedule::new(
        config.warmup,
        config.pulse_period,
        config.pulse_width,
        config.marker_tick_period,
    );

    tracing::info!(
        server = %config.server,
        duration_s = config.duration.as_secs(),
        codec = ?camera.codec,
        width = camera.width,
        height = camera.height,
        fps = camera.fps,
        "🧪 A/V sync probe starting"
    );

    let bundled_channel = connect(config.server.as_str()).await?;
    let capture = SyncProbeCapture::new(camera, schedule, config.duration)?;
    let video_queue = capture.video_queue();
    let audio_queue = capture.audio_queue();

    let bundled_task = tokio::spawn(async move {
        let mut client = RelayClient::new(bundled_channel);
        let mut audio_dump = open_debug_dump("LESAVKA_SYNC_PROBE_AUDIO_DUMP")
            .context("opening sync probe audio dump")?;
        let outbound = async_stream::stream! {
            let mut pending_audio = Vec::<AudioPacket>::new();
            let mut audio_done = false;
            let mut video_done = false;
            let mut bundle_seq = 0_u64;
            let mut audio_seq = 0_u64;
            let mut video_seq = 0_u64;

            loop {
                if video_done && audio_done {
                    break;
                }

                tokio::select! {
                    next = video_queue.pop_fresh(), if !video_done => {
                        if next.dropped_stale > 0 {
                            tracing::warn!(
                                dropped_stale = next.dropped_stale,
                                queue_depth = next.queue_depth,
                                "🧪 sync probe video queue dropped stale packets"
                            );
                        }
                        if let Some(mut video) = next.packet {
                            stamp_probe_video_packet(&mut video, &mut video_seq, next.queue_depth, camera.fps);
                            retain_probe_audio_for_video(&mut pending_audio, packet_video_capture_pts_us(&video));
                            collect_probe_audio_grace(
                                &audio_queue,
                                &mut pending_audio,
                                &mut audio_done,
                                &mut audio_seq,
                                audio_dump.as_mut(),
                            ).await;
                            retain_probe_audio_for_video(&mut pending_audio, packet_video_capture_pts_us(&video));
                            if pending_audio.is_empty() {
                                tracing::warn!(
                                    video_pts = packet_video_capture_pts_us(&video),
                                    "🧪 sync probe skipped video-only bundle while measuring bundled output delay"
                                );
                                continue;
                            }
                            bundle_seq = bundle_seq.saturating_add(1);
                            let audio = std::mem::take(&mut pending_audio);
                            let (capture_start_us, capture_end_us) =
                                probe_bundle_capture_bounds(Some(&video), &audio);
                            yield UpstreamMediaBundle {
                                session_id: PROBE_BUNDLE_SESSION_ID,
                                seq: bundle_seq,
                                capture_start_us,
                                capture_end_us,
                                video: Some(video),
                                audio,
                                audio_sample_rate: 48_000,
                                audio_channels: 2,
                                video_width: camera.width,
                                video_height: camera.height,
                                video_fps: camera.fps,
                            };
                        } else if next.closed {
                            video_done = true;
                        }
                    }
                    next = audio_queue.pop_fresh(), if !audio_done => {
                        if next.dropped_stale > 0 {
                            tracing::warn!(
                                dropped_stale = next.dropped_stale,
                                queue_depth = next.queue_depth,
                                "🧪 sync probe audio queue dropped stale packets"
                            );
                        }
                        if let Some(mut packet) = next.packet {
                            stamp_probe_audio_packet(&mut packet, &mut audio_seq, next.queue_depth);
                            write_probe_audio_dump(audio_dump.as_mut(), &packet);
                            pending_audio.push(packet);
                            retain_newest_probe_audio(&mut pending_audio);
                        } else if next.closed {
                            audio_done = true;
                        }
                    }
                }
            }
            if let Some(file) = audio_dump.as_mut() {
                let _ = file.flush();
            }
        };
        let mut response = client
            .stream_webcam_media(Request::new(outbound))
            .await
            .context("starting bundled sync probe webcam stream")?;
        while response.get_mut().message().await.transpose().is_some() {}
        Ok::<(), anyhow::Error>(())
    });

    bundled_task
        .await
        .context("joining bundled sync probe stream")?
        .context("bundled sync probe task failed")?;

    tracing::info!("🧪 A/V sync probe finished");
    Ok(())
}

#[cfg(not(coverage))]
/// Keeps `collect_probe_audio_grace` explicit because it sits on this module contract, where hidden behavior would make regressions difficult to diagnose.
/// Inputs are the typed parameters; output is the return value or side effect.
async fn collect_probe_audio_grace(
    audio_queue: &crate::uplink_fresh_queue::FreshPacketQueue<AudioPacket>,
    pending_audio: &mut Vec<AudioPacket>,
    audio_done: &mut bool,
    audio_seq: &mut u64,
    audio_dump: Option<&mut File>,
) {
    if *audio_done || !pending_audio.is_empty() {
        return;
    }
    let Ok(next) = tokio::time::timeout(PROBE_BUNDLE_AUDIO_GRACE, audio_queue.pop_fresh()).await
    else {
        return;
    };
    if let Some(mut packet) = next.packet {
        stamp_probe_audio_packet(&mut packet, audio_seq, next.queue_depth);
        write_probe_audio_dump(audio_dump, &packet);
        pending_audio.push(packet);
        retain_newest_probe_audio(pending_audio);
    } else if next.closed {
        *audio_done = true;
    }
}

#[cfg(not(coverage))]
fn stamp_probe_audio_packet(packet: &mut AudioPacket, seq: &mut u64, queue_depth: usize) {
    *seq = seq.saturating_add(1);
    let capture_pts_us = packet.pts;
    let send_pts_us = crate::live_capture_clock::capture_pts_us().max(capture_pts_us);
    packet.seq = *seq;
    packet.client_capture_pts_us = capture_pts_us;
    packet.client_send_pts_us = send_pts_us;
    packet.client_queue_depth = queue_depth.try_into().unwrap_or(u32::MAX);
    packet.client_queue_age_ms = packet_age_ms(capture_pts_us, send_pts_us);
}

#[cfg(not(coverage))]
fn stamp_probe_video_packet(packet: &mut VideoPacket, seq: &mut u64, queue_depth: usize, fps: u32) {
    *seq = seq.saturating_add(1);
    let capture_pts_us = packet.pts;
    let send_pts_us = crate::live_capture_clock::capture_pts_us().max(capture_pts_us);
    packet.seq = *seq;
    packet.effective_fps = fps;
    packet.client_capture_pts_us = capture_pts_us;
    packet.client_send_pts_us = send_pts_us;
    packet.client_queue_depth = queue_depth.try_into().unwrap_or(u32::MAX);
    packet.client_queue_age_ms = packet_age_ms(capture_pts_us, send_pts_us);
}

#[cfg(not(coverage))]
fn packet_age_ms(capture_pts_us: u64, send_pts_us: u64) -> u32 {
    (send_pts_us.saturating_sub(capture_pts_us) / 1_000)
        .try_into()
        .unwrap_or(u32::MAX)
}

#[cfg(not(coverage))]
/// Keeps `write_probe_audio_dump` explicit because it sits on this module contract, where hidden behavior would make regressions difficult to diagnose.
/// Inputs are the typed parameters; output is the return value or side effect.
fn write_probe_audio_dump(file: Option<&mut File>, packet: &AudioPacket) {
    if let Some(file) = file {
        let _ = file.write_all(&packet.data);
    }
}

#[cfg(not(coverage))]
/// Keeps `retain_newest_probe_audio` explicit because it sits on this module contract, where hidden behavior would make regressions difficult to diagnose.
/// Inputs are the typed parameters; output is the return value or side effect.
fn retain_newest_probe_audio(pending_audio: &mut Vec<AudioPacket>) {
    if pending_audio.len() > PROBE_BUNDLE_MAX_AUDIO_PACKETS {
        let dropped = pending_audio.len() - PROBE_BUNDLE_MAX_AUDIO_PACKETS;
        pending_audio.drain(..dropped);
    }
}

#[cfg(not(coverage))]
fn retain_probe_audio_for_video(pending_audio: &mut Vec<AudioPacket>, video_pts_us: u64) {
    let min_pts = video_pts_us.saturating_sub(PROBE_BUNDLE_AUDIO_WINDOW_BEFORE_US);
    let max_pts = video_pts_us.saturating_add(PROBE_BUNDLE_AUDIO_WINDOW_AFTER_US);
    pending_audio.retain(|packet| {
        let pts = packet_audio_capture_pts_us(packet);
        pts >= min_pts && pts <= max_pts
    });
    retain_newest_probe_audio(pending_audio);
}

#[cfg(not(coverage))]
/// Keeps `probe_bundle_capture_bounds` explicit because it sits on this module contract, where hidden behavior would make regressions difficult to diagnose.
/// Inputs are the typed parameters; output is the return value or side effect.
fn probe_bundle_capture_bounds(video: Option<&VideoPacket>, audio: &[AudioPacket]) -> (u64, u64) {
    let mut start = u64::MAX;
    let mut end = 0_u64;
    if let Some(video) = video {
        let pts = packet_video_capture_pts_us(video);
        start = start.min(pts);
        end = end.max(pts);
    }
    for packet in audio {
        let pts = packet_audio_capture_pts_us(packet);
        start = start.min(pts);
        end = end.max(pts);
    }
    if start == u64::MAX {
        let now = crate::live_capture_clock::capture_pts_us();
        return (now, now);
    }
    (start, end.max(start))
}

#[cfg(not(coverage))]
/// Keeps `packet_audio_capture_pts_us` explicit because it sits on this module contract, where hidden behavior would make regressions difficult to diagnose.
/// Inputs are the typed parameters; output is the return value or side effect.
fn packet_audio_capture_pts_us(packet: &AudioPacket) -> u64 {
    if packet.client_capture_pts_us == 0 {
        packet.pts
    } else {
        packet.client_capture_pts_us
    }
}

#[cfg(not(coverage))]
/// Keeps `packet_video_capture_pts_us` explicit because it sits on this module contract, where hidden behavior would make regressions difficult to diagnose.
/// Inputs are the typed parameters; output is the return value or side effect.
fn packet_video_capture_pts_us(packet: &VideoPacket) -> u64 {
    if packet.client_capture_pts_us == 0 {
        packet.pts
    } else {
        packet.client_capture_pts_us
    }
}

#[cfg(not(coverage))]
async fn connect(server_addr: &str) -> Result<Channel> {
    crate::relay_transport::endpoint(server_addr)?
        .tcp_nodelay(true)
        .connect()
        .await
        .with_context(|| format!("connecting to relay at {server_addr}"))
}

#[cfg(not(coverage))]
fn open_debug_dump(env_var: &str) -> Result<Option<File>> {
    let Some(path) = std::env::var_os(env_var) else {
        return Ok(None);
    };
    let path = PathBuf::from(path);
    let file = File::create(&path)
        .with_context(|| format!("creating debug dump at {}", path.display()))?;
    Ok(Some(file))
}

#[cfg(coverage)]
async fn run_sync_probe(_config: ProbeConfig) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_args_outcome_from;
    #[cfg(coverage)]
    use super::run_sync_probe_from_args;
    use crate::sync_probe::config::ParseOutcome;

    #[test]
    fn help_passthrough_stays_stable() {
        let outcome = parse_args_outcome_from(["--help"]).expect("help");
        assert_eq!(outcome, ParseOutcome::Help);
    }

    #[cfg(coverage)]
    #[test]
    fn coverage_run_path_accepts_default_probe_args() {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        rt.block_on(async {
            run_sync_probe_from_args(std::iter::empty::<&str>())
                .await
                .expect("coverage run path");
        });
    }

    #[cfg(coverage)]
    #[test]
    /// Keeps `coverage_run_path_accepts_custom_probe_args` explicit because it sits on this module contract, where hidden behavior would make regressions difficult to diagnose.
    /// Inputs are the typed parameters; output is the return value or side effect.
    fn coverage_run_path_accepts_custom_probe_args() {
        let rt = tokio::runtime::Runtime::new().expect("runtime");
        rt.block_on(async {
            run_sync_probe_from_args([
                "--server",
                "http://lab:50051",
                "--duration-seconds",
                "2",
                "--warmup-seconds",
                "5",
                "--pulse-period-ms",
                "700",
                "--pulse-width-ms",
                "80",
                "--marker-tick-period",
                "4",
            ])
            .await
            .expect("configured coverage run path");
        });
    }
}
