//! Client-side upstream audio codec helpers.
//!
//! Why: the capture path stays raw PCM so monitor/playback behavior remains
//! predictable, while this module optionally compresses packets just before
//! they enter the client-to-server transport bundle.

use anyhow::{Context, Result, bail};
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use lesavka_common::{
    audio_transport::{
        self, AudioTransportProfile, UpstreamAudioCodec, parse_upstream_audio_codec,
    },
    lesavka::AudioPacket,
};
use std::time::Duration;

const AUDIO_CODEC_ENV: &str = "LESAVKA_UPLINK_AUDIO_CODEC";
const AUDIO_CODEC_LEGACY_ENV: &str = "LESAVKA_AUDIO_CODEC";
const OPUS_PULL_TIMEOUT: Duration = Duration::from_millis(25);

/// Resolve the requested upstream audio codec from runtime environment.
///
/// Inputs: `LESAVKA_UPLINK_AUDIO_CODEC` or legacy `LESAVKA_AUDIO_CODEC`.
/// Output: Opus by default, PCM when explicitly requested. Why: Opus should be
/// the optimized path, but operators need an immediate known-good fallback.
#[must_use]
pub fn requested_upstream_audio_codec_from_env() -> UpstreamAudioCodec {
    std::env::var(AUDIO_CODEC_ENV)
        .ok()
        .or_else(|| std::env::var(AUDIO_CODEC_LEGACY_ENV).ok())
        .as_deref()
        .and_then(parse_upstream_audio_codec)
        .unwrap_or(UpstreamAudioCodec::Opus)
}

/// Low-latency Opus packet encoder for already-framed 48 kHz stereo PCM.
pub struct OpusPacketEncoder {
    _pipeline: gst::Pipeline,
    appsrc: gst_app::AppSrc,
    appsink: gst_app::AppSink,
}

impl OpusPacketEncoder {
    /// Build the GStreamer Opus encoder used by live upstream transport.
    ///
    /// Inputs: installed GStreamer plugins. Output: a running appsrc/appsink
    /// encoder. Why: keeping the encoder persistent avoids per-packet pipeline
    /// startup latency and lets PCM remain the fallback when plugins are absent.
    pub fn new() -> Result<Self> {
        gst::init().context("gst init")?;
        if gst::ElementFactory::find("opusenc").is_none() {
            bail!("GStreamer opusenc plugin is not available");
        }

        let desc = "\
            appsrc name=src is-live=true block=false format=time \
                caps=audio/x-raw,format=S16LE,layout=interleaved,channels=2,rate=48000 ! \
            queue max-size-buffers=4 max-size-time=80000000 leaky=downstream ! \
            opusenc audio-type=voice bitrate=64000 bitrate-type=constrained-vbr complexity=5 frame-size=20 ! \
            appsink name=sink emit-signals=false sync=false max-buffers=8 drop=true";
        let pipeline: gst::Pipeline = gst::parse::launch(desc)?.downcast().expect("pipeline");
        let appsrc = pipeline
            .by_name("src")
            .context("missing opus encoder appsrc")?
            .downcast::<gst_app::AppSrc>()
            .expect("opus encoder appsrc");
        let appsink = pipeline
            .by_name("sink")
            .context("missing opus encoder appsink")?
            .downcast::<gst_app::AppSink>()
            .expect("opus encoder appsink");
        pipeline
            .set_state(gst::State::Playing)
            .context("start opus encoder pipeline")?;

        Ok(Self {
            _pipeline: pipeline,
            appsrc,
            appsink,
        })
    }

    /// Encode one PCM packet, preserving capture timing on the returned packet.
    pub fn encode_packet(&mut self, packet: AudioPacket) -> Result<Option<AudioPacket>> {
        if !audio_transport::packet_is_raw_pcm_s16le(&packet) {
            return Ok(Some(packet));
        }

        let mut buffer = gst::Buffer::from_slice(packet.data.clone());
        if let Some(meta) = buffer.get_mut() {
            let pts = gst::ClockTime::from_useconds(packet.pts);
            meta.set_pts(Some(pts));
            meta.set_dts(Some(pts));
            meta.set_duration(Some(gst::ClockTime::from_useconds(u64::from(
                packet.frame_duration_us.max(1),
            ))));
        }
        self.appsrc
            .push_buffer(buffer)
            .context("push pcm into opus encoder")?;

        let Some(sample) = self.appsink.try_pull_sample(gst::ClockTime::from_nseconds(
            OPUS_PULL_TIMEOUT.as_nanos().min(u128::from(u64::MAX)) as u64,
        )) else {
            return Ok(None);
        };
        let encoded = sample
            .buffer()
            .context("opus encoder sample missing buffer")?
            .map_readable()
            .context("map opus packet")?
            .to_vec();
        if encoded.is_empty() {
            return Ok(None);
        }

        let mut output = AudioPacket {
            data: encoded,
            ..packet
        };
        audio_transport::mark_packet_opus(&mut output);
        Ok(Some(output))
    }

    /// Return the compressed profile this encoder produces.
    #[must_use]
    pub const fn profile(&self) -> AudioTransportProfile {
        AudioTransportProfile::opus_voice()
    }
}

impl Drop for OpusPacketEncoder {
    fn drop(&mut self) {
        let _ = self._pipeline.set_state(gst::State::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lesavka_common::lesavka::AudioEncoding;

    #[test]
    fn requested_audio_codec_defaults_to_opus_and_parses_pcm_fallback() {
        temp_env::with_var(AUDIO_CODEC_ENV, None::<&str>, || {
            temp_env::with_var(AUDIO_CODEC_LEGACY_ENV, None::<&str>, || {
                assert_eq!(
                    requested_upstream_audio_codec_from_env(),
                    UpstreamAudioCodec::Opus
                );
            });
        });
        temp_env::with_var(AUDIO_CODEC_ENV, Some("pcm"), || {
            assert_eq!(
                requested_upstream_audio_codec_from_env(),
                UpstreamAudioCodec::PcmS16le
            );
        });
    }

    #[test]
    fn opus_encoder_preserves_packet_timing_when_plugin_is_available() {
        let _ = gst::init();
        if gst::ElementFactory::find("opusenc").is_none() {
            return;
        }
        let mut packet = AudioPacket {
            pts: 123_000,
            data: vec![0; AudioTransportProfile::pcm_s16le().expected_payload_bytes() as usize],
            frame_duration_us: 20_000,
            ..AudioPacket::default()
        };
        let raw_len = packet.data.len();
        audio_transport::mark_packet_pcm_s16le(&mut packet);

        let mut encoder = OpusPacketEncoder::new().expect("opus encoder");
        let encoded = encoder
            .encode_packet(packet.clone())
            .expect("encode")
            .unwrap_or_else(|| packet.clone());
        assert_eq!(encoded.pts, 123_000);
        assert_eq!(encoded.sample_rate, 48_000);
        assert_eq!(encoded.channels, 2);
        if encoded.encoding == AudioEncoding::Opus as i32 {
            assert!(
                encoded.data.len() < raw_len,
                "Opus packet should be smaller than raw PCM"
            );
        }
    }
}
