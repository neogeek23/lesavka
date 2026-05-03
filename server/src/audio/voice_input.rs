pub struct ClipTap {
    buf: Vec<u8>,
    tag: &'static str,
    next_dump: Instant,
    period: Duration,
}

impl ClipTap {
    pub fn new(tag: &'static str, period: Duration) -> Self {
        Self {
            buf: Vec::with_capacity(260_000),
            tag,
            next_dump: Instant::now() + period,
            period,
        }
    }
    pub fn feed(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
        if self.buf.len() > 256_000 {
            self.buf.drain(..self.buf.len() - 256_000);
        }
        if Instant::now() >= self.next_dump {
            self.flush();
            self.next_dump += self.period;
        }
    }
    pub fn flush(&mut self) {
        if self.buf.is_empty() {
            return;
        }
        let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let path = format!("/tmp/{}-{}.s16le", self.tag, ts);
        let _ = std::fs::write(&path, &self.buf);
        self.buf.clear();
    }
}
impl Drop for ClipTap {
    fn drop(&mut self) {
        self.flush()
    }
}

const VOICE_SAMPLE_RATE: u64 = 48_000;
const VOICE_CHANNELS: usize = 2;
const VOICE_SAMPLE_BYTES: usize = std::mem::size_of::<i16>();

// ────────────────────── microphone sink  ────────────────────────────────
pub struct Voice {
    appsrc: gst_app::AppSrc,
    _pipe: gst::Pipeline, // keep pipeline alive
    clock_aligned: bool,
    tap: ClipTap,
}

impl Drop for Voice {
    fn drop(&mut self) {
        let _ = self._pipe.set_state(gst::State::Null);
    }
}

fn voice_input_caps() -> gst::Caps {
    gst::Caps::builder("audio/x-raw")
        .field("format", "S16LE")
        .field("layout", "interleaved")
        .field("rate", VOICE_SAMPLE_RATE as i32)
        .field("channels", VOICE_CHANNELS as i32)
        .build()
}

fn voice_sink_buffer_time_us() -> i64 {
    positive_voice_sink_timing_env("LESAVKA_UAC_BUFFER_TIME_US", 120_000)
}

fn voice_sink_latency_time_us() -> i64 {
    positive_voice_sink_timing_env("LESAVKA_UAC_LATENCY_TIME_US", 40_000)
}

fn voice_sink_compensation_us() -> i64 {
    std::env::var("LESAVKA_UAC_COMPENSATION_US")
        .ok()
        .and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|value| *value >= 0)
        .unwrap_or_else(default_voice_sink_compensation_us)
}

fn default_voice_sink_compensation_us() -> i64 {
    let cfg = crate::camera::current_camera_config();
    if cfg.output == crate::camera::CameraOutput::Hdmi {
        // Bench captures on the real HDMI/UAC host path still show gadget audio
        // arriving about 205 ms ahead of the HDMI camera feed once the shared
        // upstream playout is stable, so keep a modest default audio holdback.
        non_negative_voice_sink_timing_env("LESAVKA_UAC_HDMI_COMPENSATION_US", 205_000)
    } else {
        0
    }
}

fn positive_voice_sink_timing_env(name: &str, default: i64) -> i64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

fn non_negative_voice_sink_timing_env(name: &str, default: i64) -> i64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|value| *value >= 0)
        .unwrap_or(default)
}

fn voice_sink_session_clock_align_enabled() -> bool {
    std::env::var("LESAVKA_UAC_SESSION_CLOCK_ALIGN")
        .ok()
        .map(|value| {
            let trimmed = value.trim();
            !(trimmed.eq_ignore_ascii_case("0")
                || trimmed.eq_ignore_ascii_case("false")
                || trimmed.eq_ignore_ascii_case("no")
                || trimmed.eq_ignore_ascii_case("off"))
        })
        .unwrap_or(true)
}

fn voice_sink_delay_queue_enabled(compensation_us: i64) -> bool {
    compensation_us > 0
}

fn voice_appsrc_max_buffers() -> u64 {
    positive_voice_appsrc_limit_env("LESAVKA_UAC_APP_MAX_BUFFERS", 16)
}

fn voice_appsrc_max_bytes() -> u64 {
    positive_voice_appsrc_limit_env("LESAVKA_UAC_APP_MAX_BYTES", 65_536)
}

fn voice_appsrc_max_time_ns() -> u64 {
    positive_voice_appsrc_limit_env("LESAVKA_UAC_APP_MAX_TIME_NS", 200_000_000)
}

fn positive_voice_appsrc_limit_env(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

#[cfg(not(coverage))]
fn configure_voice_appsrc(appsrc: &gst_app::AppSrc) {
    use gst::prelude::*;

    appsrc.set_property("block", false);
    if appsrc.has_property("max-buffers", None) {
        appsrc.set_property("max-buffers", voice_appsrc_max_buffers());
    }
    if appsrc.has_property("max-bytes", None) {
        appsrc.set_property("max-bytes", voice_appsrc_max_bytes());
    }
    if appsrc.has_property("max-time", None) {
        appsrc.set_property("max-time", voice_appsrc_max_time_ns());
    }
    if appsrc.has_property("leaky-type", None) {
        appsrc.set_property_from_str("leaky-type", "none");
    }
}

impl Voice {
    #[cfg(coverage)]
    pub async fn new(_alsa_dev: &str) -> anyhow::Result<Self> {
        gst::init().context("gst init")?;

        let pipeline = gst::Pipeline::new();
        let appsrc = gst::ElementFactory::make("appsrc")
            .build()
            .context("make appsrc")?
            .downcast::<gst_app::AppSrc>()
            .expect("appsrc");
        appsrc.set_format(gst::Format::Time);
        appsrc.set_is_live(true);
        appsrc.set_caps(Some(&voice_input_caps()));

        let sink = gst::ElementFactory::make("fakesink")
            .build()
            .context("make fakesink")?;
        pipeline.add_many(&[appsrc.upcast_ref(), &sink])?;
        gst::Element::link_many(&[appsrc.upcast_ref(), &sink])?;
        start_pipeline_or_reset(&pipeline, "starting voice pipeline")?;

        Ok(Self {
            appsrc,
            _pipe: pipeline,
            clock_aligned: false,
            tap: ClipTap::new("voice", Duration::from_secs(60)),
        })
    }

    #[cfg(not(coverage))]
    pub async fn new(alsa_dev: &str) -> anyhow::Result<Self> {
        use gst::prelude::*;

        gst::init().context("gst init")?;

        // pipeline
        let pipeline = gst::Pipeline::new();

        // elements
        let appsrc = gst::ElementFactory::make("appsrc")
            .build()
            .context("make appsrc")?
            .downcast::<gst_app::AppSrc>()
            .unwrap();

        // dedicated AppSrc helpers exist and avoid the needless `?`
        appsrc.set_caps(Some(&voice_input_caps()));
        appsrc.set_format(gst::Format::Time);
        appsrc.set_is_live(true);
        configure_voice_appsrc(&appsrc);

        let convert = gst::ElementFactory::make("audioconvert")
            .build()
            .context("make audioconvert")?;
        let resample = gst::ElementFactory::make("audioresample")
            .build()
            .context("make audioresample")?;
        let caps = gst::Caps::builder("audio/x-raw")
            .field("format", "S16LE")
            .field("channels", VOICE_CHANNELS as i32)
            .field("rate", VOICE_SAMPLE_RATE as i32)
            .build();
        let capsfilter = gst::ElementFactory::make("capsfilter")
            .property("caps", &caps)
            .build()
            .context("make capsfilter")?;
        let level = gst::ElementFactory::make("level")
            .name("voice_level_pre_queue")
            .property("interval", 1_000_000_000u64)
            .property("message", true)
            .build()
            .context("make voice pre-queue level probe")?;
        let alsa_sink = gst::ElementFactory::make("alsasink")
            .build()
            .context("make alsasink")?;
        let delay_queue = gst::ElementFactory::make("queue")
            .build()
            .context("make voice delay queue")?;
        let post_level = gst::ElementFactory::make("level")
            .name("voice_level_post_queue")
            .property("interval", 1_000_000_000u64)
            .property("message", true)
            .build()
            .context("make voice post-queue level probe")?;
        let buffer_time_us = voice_sink_buffer_time_us();
        let latency_time_us = voice_sink_latency_time_us();
        let compensation_us = voice_sink_compensation_us();
        let clock_align_enabled = voice_sink_session_clock_align_enabled();
        let compensation_ns = (compensation_us.max(0) as u64).saturating_mul(1_000);
        let delay_queue_enabled = voice_sink_delay_queue_enabled(compensation_us);

        alsa_sink.set_property("device", alsa_dev);
        alsa_sink.set_property("sync", clock_align_enabled);
        // The UAC gadget is a live sink, so async preroll buys us little and
        // has repeatedly stranded post-queue buffers behind a sink that never
        // fully arms. Keep timestamp sync, but let the sink start immediately.
        alsa_sink.set_property("async", false);
        alsa_sink.set_property("enable-last-sample", false);
        alsa_sink.set_property("provide-clock", false);
        alsa_sink.set_property("buffer-time", buffer_time_us);
        alsa_sink.set_property("latency-time", latency_time_us);
        if delay_queue_enabled {
            delay_queue.set_property("max-size-buffers", 0u32);
            delay_queue.set_property("max-size-bytes", 0u32);
            delay_queue.set_property("max-size-time", compensation_ns);
            delay_queue.set_property("min-threshold-time", compensation_ns);
        }
        tracing::info!(
            %alsa_dev,
            buffer_time_us,
            latency_time_us,
            compensation_us,
            delay_queue_enabled,
            clock_align_enabled,
            "🎤 UAC sink call-stability timing armed"
        );
        if clock_align_enabled {
            crate::media_timing::prepare_pipeline_clock_sync(&pipeline);
        }

        if delay_queue_enabled {
            pipeline.add_many([
                appsrc.upcast_ref(),
                &convert,
                &resample,
                &capsfilter,
                &level,
                &delay_queue,
                &post_level,
                &alsa_sink,
            ])?;
        } else {
            pipeline.add_many([
                appsrc.upcast_ref(),
                &convert,
                &resample,
                &capsfilter,
                &level,
                &post_level,
                &alsa_sink,
            ])?;
        }
        appsrc.link(&convert)?;
        if delay_queue_enabled {
            gst::Element::link_many([
                &convert,
                &resample,
                &capsfilter,
                &level,
                &delay_queue,
                &post_level,
                &alsa_sink,
            ])?;
        } else {
            gst::Element::link_many([
                &convert,
                &resample,
                &capsfilter,
                &level,
                &post_level,
                &alsa_sink,
            ])?;
        }

        let bus = pipeline.bus().context("voice pipeline bus")?;

        // underrun ≠ error – just show a warning
        // let _id = alsa_sink.connect("underrun", false, |_| {
        //     tracing::warn!("⚠️  USB playback underrun – host muted/not reading");
        //     None
        // });

        start_pipeline_or_reset(&pipeline, "starting voice pipeline")?;
        spawn_pipeline_bus_logger(bus, "voice", "🎤 voice pipeline ▶️");

        Ok(Self {
            appsrc,
            _pipe: pipeline,
            clock_aligned: !clock_align_enabled,
            tap: ClipTap::new("voice", Duration::from_secs(60)),
        })
    }

    pub fn push(&mut self, pkt: &AudioPacket) {
        self.tap.feed(&pkt.data);
        if !self.clock_aligned {
            crate::media_timing::align_pipeline_to_session_clock(&self._pipe, pkt.pts);
            self.clock_aligned = true;
        }

        let mut buf = gst::Buffer::from_slice(pkt.data.clone());
        if let Some(meta) = buf.get_mut() {
            let ts = gst::ClockTime::from_useconds(pkt.pts);
            meta.set_pts(Some(ts));
            meta.set_dts(Some(ts));
            meta.set_duration(Some(gst::ClockTime::from_useconds(
                voice_packet_duration_us(pkt.data.len()),
            )));
        }

        if let Err(err) = self.appsrc.push_buffer(buf) {
            tracing::warn!(
                target: "lesavka_server::audio",
                %err,
                pts = pkt.pts,
                bytes = pkt.data.len(),
                "🎤⚠️  UAC appsrc rejected upstream microphone packet"
            );
        }
    }
    pub fn finish(&mut self) {
        self.tap.flush();
        let _ = self.appsrc.end_of_stream();
    }
}

fn voice_packet_duration_us(bytes: usize) -> u64 {
    let bytes_per_frame = VOICE_CHANNELS * VOICE_SAMPLE_BYTES;
    let frames = bytes / bytes_per_frame.max(1);
    (((frames as u128 * 1_000_000u128) / VOICE_SAMPLE_RATE as u128).min(u64::MAX as u128)
        as u64)
        .max(1)
}

#[cfg(test)]
mod voice_sink_timing_tests {
    use crate::camera::update_camera_config;
    use super::{voice_sink_buffer_time_us, voice_sink_latency_time_us};
    use super::{default_voice_sink_compensation_us, voice_sink_compensation_us};
    use super::{voice_appsrc_max_buffers, voice_appsrc_max_bytes, voice_appsrc_max_time_ns};

    #[test]
    fn voice_sink_timing_defaults_stay_live_call_friendly() {
        temp_env::with_var_unset("LESAVKA_UAC_BUFFER_TIME_US", || {
            temp_env::with_var_unset("LESAVKA_UAC_LATENCY_TIME_US", || {
                temp_env::with_var_unset("LESAVKA_UAC_COMPENSATION_US", || {
                    temp_env::with_var_unset("LESAVKA_UAC_HDMI_COMPENSATION_US", || {
                        temp_env::with_var("LESAVKA_CAM_OUTPUT", Some("uvc"), || {
                            update_camera_config();
                            assert_eq!(voice_sink_buffer_time_us(), 120_000);
                            assert_eq!(voice_sink_latency_time_us(), 40_000);
                            assert_eq!(voice_sink_compensation_us(), 0);
                        });
                    });
                });
            });
        });
    }

    #[test]
    fn voice_appsrc_limits_default_to_a_call_stability_window() {
        temp_env::with_var_unset("LESAVKA_UAC_APP_MAX_BUFFERS", || {
            temp_env::with_var_unset("LESAVKA_UAC_APP_MAX_BYTES", || {
                temp_env::with_var_unset("LESAVKA_UAC_APP_MAX_TIME_NS", || {
                    assert_eq!(voice_appsrc_max_buffers(), 16);
                    assert_eq!(voice_appsrc_max_bytes(), 65_536);
                    assert_eq!(voice_appsrc_max_time_ns(), 200_000_000);
                });
            });
        });
    }

    #[test]
    fn voice_appsrc_limits_accept_positive_overrides_only() {
        temp_env::with_var("LESAVKA_UAC_APP_MAX_BUFFERS", Some("12"), || {
            temp_env::with_var("LESAVKA_UAC_APP_MAX_BYTES", Some("65536"), || {
                temp_env::with_var("LESAVKA_UAC_APP_MAX_TIME_NS", Some("10000000"), || {
                    assert_eq!(voice_appsrc_max_buffers(), 12);
                    assert_eq!(voice_appsrc_max_bytes(), 65_536);
                    assert_eq!(voice_appsrc_max_time_ns(), 10_000_000);
                });
            });
        });

        temp_env::with_var("LESAVKA_UAC_APP_MAX_BUFFERS", Some("0"), || {
            temp_env::with_var("LESAVKA_UAC_APP_MAX_BYTES", Some("nope"), || {
                temp_env::with_var("LESAVKA_UAC_APP_MAX_TIME_NS", Some("0"), || {
                    assert_eq!(voice_appsrc_max_buffers(), 16);
                    assert_eq!(voice_appsrc_max_bytes(), 65_536);
                    assert_eq!(voice_appsrc_max_time_ns(), 200_000_000);
                });
            });
        });
    }

    #[test]
    fn voice_sink_timing_env_accepts_positive_overrides_only() {
        temp_env::with_var("LESAVKA_CAM_OUTPUT", Some("uvc"), || {
            update_camera_config();
            temp_env::with_var("LESAVKA_UAC_BUFFER_TIME_US", Some("42000"), || {
                temp_env::with_var("LESAVKA_UAC_LATENCY_TIME_US", Some("7000"), || {
                    assert_eq!(voice_sink_buffer_time_us(), 42_000);
                    assert_eq!(voice_sink_latency_time_us(), 7_000);
                    assert_eq!(voice_sink_compensation_us(), 0);
                });
            });
        });

        temp_env::with_var("LESAVKA_CAM_OUTPUT", Some("uvc"), || {
            update_camera_config();
            temp_env::with_var("LESAVKA_UAC_BUFFER_TIME_US", Some("0"), || {
                temp_env::with_var("LESAVKA_UAC_LATENCY_TIME_US", Some("-5"), || {
                    temp_env::with_var("LESAVKA_UAC_COMPENSATION_US", Some("166667"), || {
                        assert_eq!(voice_sink_buffer_time_us(), 120_000);
                        assert_eq!(voice_sink_latency_time_us(), 40_000);
                        assert_eq!(voice_sink_compensation_us(), 166_667);
                    });
                });
            });
        });

        temp_env::with_var("LESAVKA_CAM_OUTPUT", Some("uvc"), || {
            update_camera_config();
            temp_env::with_var("LESAVKA_UAC_COMPENSATION_US", Some("-5"), || {
                temp_env::with_var("LESAVKA_UAC_BUFFER_TIME_US", Some("0"), || {
                    temp_env::with_var("LESAVKA_UAC_LATENCY_TIME_US", Some("-5"), || {
                        assert_eq!(voice_sink_buffer_time_us(), 120_000);
                        assert_eq!(voice_sink_latency_time_us(), 40_000);
                        assert_eq!(voice_sink_compensation_us(), 0);
                    });
                });
            });
        });
    }

    #[test]
    fn hdmi_sink_compensation_defaults_to_hdmi_specific_delay() {
        temp_env::with_var_unset("LESAVKA_UAC_COMPENSATION_US", || {
            temp_env::with_var_unset("LESAVKA_UAC_HDMI_COMPENSATION_US", || {
                temp_env::with_var("LESAVKA_CAM_OUTPUT", Some("hdmi"), || {
                    update_camera_config();
                    assert_eq!(default_voice_sink_compensation_us(), 205_000);
                    assert_eq!(voice_sink_compensation_us(), 205_000);
                });
            });
        });
    }

    #[test]
    fn explicit_compensation_override_wins_over_hdmi_default() {
        temp_env::with_var("LESAVKA_CAM_OUTPUT", Some("hdmi"), || {
            update_camera_config();
            temp_env::with_var("LESAVKA_UAC_HDMI_COMPENSATION_US", Some("120000"), || {
                temp_env::with_var("LESAVKA_UAC_COMPENSATION_US", Some("90000"), || {
                    assert_eq!(default_voice_sink_compensation_us(), 120_000);
                    assert_eq!(voice_sink_compensation_us(), 90_000);
                });
            });
        });
    }

    #[test]
    fn session_clock_alignment_defaults_on_and_accepts_disable_overrides() {
        temp_env::with_var_unset("LESAVKA_UAC_SESSION_CLOCK_ALIGN", || {
            assert!(super::voice_sink_session_clock_align_enabled());
        });

        for disabled in ["0", "false", "no", "off"] {
            temp_env::with_var("LESAVKA_UAC_SESSION_CLOCK_ALIGN", Some(disabled), || {
                assert!(!super::voice_sink_session_clock_align_enabled());
            });
        }

        temp_env::with_var("LESAVKA_UAC_SESSION_CLOCK_ALIGN", Some("1"), || {
            assert!(super::voice_sink_session_clock_align_enabled());
        });
    }

    #[test]
    fn delay_queue_turns_on_only_for_positive_compensation() {
        assert!(!super::voice_sink_delay_queue_enabled(-1));
        assert!(!super::voice_sink_delay_queue_enabled(0));
        assert!(super::voice_sink_delay_queue_enabled(1));
        assert!(super::voice_sink_delay_queue_enabled(90_000));
    }
}
