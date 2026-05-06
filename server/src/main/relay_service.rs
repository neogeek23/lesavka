#[cfg(not(coverage))]
const MEDIA_V2_DEFAULT_PLAYOUT_DELAY_MS: u64 = 20;
#[cfg(not(coverage))]
const MEDIA_V2_DEFAULT_MAX_LIVE_AGE_MS: u64 = 1_000;
#[cfg(not(coverage))]
const MEDIA_V2_MAX_MIXED_CAPTURE_SPAN_US: u64 = 250_000;

#[cfg(not(coverage))]
#[derive(Clone, Copy, Debug, Default)]
struct MediaV2Clock {
    base_capture_pts_us: Option<u64>,
}

#[cfg(not(coverage))]
impl MediaV2Clock {
    fn local_pts_us(&mut self, capture_pts_us: u64) -> u64 {
        let base = *self.base_capture_pts_us.get_or_insert(capture_pts_us);
        capture_pts_us.saturating_sub(base)
    }
}

#[cfg(not(coverage))]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct MediaV2BundleFacts {
    has_audio: bool,
    has_video: bool,
    capture_span_us: u64,
    max_queue_age_ms: u32,
}

#[cfg(not(coverage))]
#[derive(Clone, Copy, Debug)]
struct MediaV2HandoffSchedule {
    audio_due_at: Option<tokio::time::Instant>,
    video_due_at: Option<tokio::time::Instant>,
    common_delay: Duration,
    relative_audio_delay: Duration,
    relative_video_delay: Duration,
}

#[cfg(not(coverage))]
fn summarize_media_v2_bundle(bundle: &UpstreamMediaBundle) -> Option<MediaV2BundleFacts> {
    let mut capture_start_us = u64::MAX;
    let mut capture_end_us = 0_u64;
    let mut max_queue_age_ms = 0_u32;
    let has_video = bundle.video.is_some();
    let has_audio = !bundle.audio.is_empty();
    if let Some(video) = bundle.video.as_ref() {
        let pts = packet_video_capture_pts_us(video);
        capture_start_us = capture_start_us.min(pts);
        capture_end_us = capture_end_us.max(pts);
        max_queue_age_ms = max_queue_age_ms.max(video.client_queue_age_ms);
    }
    for audio in &bundle.audio {
        let pts = packet_audio_capture_pts_us(audio);
        capture_start_us = capture_start_us.min(pts);
        capture_end_us = capture_end_us.max(pts);
        max_queue_age_ms = max_queue_age_ms.max(audio.client_queue_age_ms);
    }
    if !has_audio && !has_video {
        return None;
    }
    if capture_start_us == u64::MAX {
        capture_start_us = 0;
    }
    Some(MediaV2BundleFacts {
        has_audio,
        has_video,
        capture_span_us: capture_end_us.saturating_sub(capture_start_us),
        max_queue_age_ms,
    })
}

#[cfg(not(coverage))]
fn packet_audio_capture_pts_us(packet: &AudioPacket) -> u64 {
    if packet.client_capture_pts_us == 0 {
        packet.pts
    } else {
        packet.client_capture_pts_us
    }
}

#[cfg(not(coverage))]
fn packet_video_capture_pts_us(packet: &VideoPacket) -> u64 {
    if packet.client_capture_pts_us == 0 {
        packet.pts
    } else {
        packet.client_capture_pts_us
    }
}

#[cfg(not(coverage))]
fn media_v2_playout_delay() -> Duration {
    std::env::var("LESAVKA_UPSTREAM_V2_PLAYOUT_DELAY_MS")
        .or_else(|_| std::env::var("LESAVKA_UPSTREAM_BUNDLED_PLAYOUT_DELAY_MS"))
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or_else(|| Duration::from_millis(MEDIA_V2_DEFAULT_PLAYOUT_DELAY_MS))
}

#[cfg(not(coverage))]
fn media_v2_max_live_age() -> Duration {
    std::env::var("LESAVKA_UPSTREAM_V2_MAX_LIVE_AGE_MS")
        .or_else(|_| std::env::var("LESAVKA_UPSTREAM_MAX_LIVE_LAG_MS"))
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or_else(|| Duration::from_millis(MEDIA_V2_DEFAULT_MAX_LIVE_AGE_MS))
}

#[cfg(not(coverage))]
fn media_v2_handoff_schedule(
    facts: MediaV2BundleFacts,
    audio_offset_us: i64,
    video_offset_us: i64,
) -> Option<MediaV2HandoffSchedule> {
    let max_live_age = media_v2_max_live_age();
    let queue_age = Duration::from_millis(u64::from(facts.max_queue_age_ms));
    if queue_age >= max_live_age {
        return None;
    }

    let mut relative_audio_delay = Duration::ZERO;
    let mut relative_video_delay = Duration::ZERO;
    if facts.has_audio && facts.has_video {
        let base_offset_us = audio_offset_us.min(video_offset_us);
        relative_audio_delay =
            Duration::from_micros(audio_offset_us.saturating_sub(base_offset_us) as u64);
        relative_video_delay =
            Duration::from_micros(video_offset_us.saturating_sub(base_offset_us) as u64);
    }
    let relative_span = relative_audio_delay.max(relative_video_delay);
    let remaining_after_offset = max_live_age
        .saturating_sub(queue_age)
        .saturating_sub(relative_span);
    let common_delay = media_v2_playout_delay().min(remaining_after_offset);
    let now = tokio::time::Instant::now();
    Some(MediaV2HandoffSchedule {
        audio_due_at: facts
            .has_audio
            .then_some(now + common_delay + relative_audio_delay),
        video_due_at: facts
            .has_video
            .then_some(now + common_delay + relative_video_delay),
        common_delay,
        relative_audio_delay,
        relative_video_delay,
    })
}

#[cfg(not(coverage))]
async fn sleep_until_media_v2(due_at: tokio::time::Instant) {
    if due_at > tokio::time::Instant::now() {
        tokio::time::sleep_until(due_at).await;
    }
}

#[cfg(not(coverage))]
async fn push_media_v2_audio(
    audio_packets: &mut Vec<AudioPacket>,
    clock: &mut MediaV2Clock,
    sink: &mut lesavka_server::audio::Voice,
    upstream_media_rt: &UpstreamMediaRuntime,
    due_at: tokio::time::Instant,
) {
    sleep_until_media_v2(due_at).await;
    for mut audio in audio_packets.drain(..) {
        let capture_pts_us = packet_audio_capture_pts_us(&audio);
        audio.pts = clock.local_pts_us(capture_pts_us);
        sink.push(&audio);
        upstream_media_rt.mark_audio_presented(audio.pts, due_at);
    }
}

#[cfg(not(coverage))]
#[allow(clippy::too_many_arguments)]
async fn feed_media_v2_video(
    video: Option<VideoPacket>,
    clock: &mut MediaV2Clock,
    relay: &Arc<lesavka_server::video::CameraRelay>,
    upstream_media_rt: &UpstreamMediaRuntime,
    due_at: tokio::time::Instant,
    video_presented_once: &mut bool,
    rpc_id: u64,
    session_id: u64,
    camera_session_id: u64,
) {
    let Some(mut video) = video else {
        return;
    };
    sleep_until_media_v2(due_at).await;
    let capture_pts_us = packet_video_capture_pts_us(&video);
    video.pts = clock.local_pts_us(capture_pts_us);
    let presented_pts = video.pts;
    relay.feed(video);
    if !*video_presented_once {
        info!(
            rpc_id,
            session_id,
            camera_session_id,
            pts = presented_pts,
            "📦 first v2 bundled video frame fed to camera sink"
        );
        *video_presented_once = true;
    }
    upstream_media_rt.mark_video_presented(presented_pts, due_at);
}

#[cfg(not(coverage))]
#[tonic::async_trait]
impl Relay for Handler {
    type StreamKeyboardStream = ReceiverStream<Result<KeyboardReport, Status>>;
    type StreamMouseStream = ReceiverStream<Result<MouseReport, Status>>;
    type CaptureVideoStream = VideoStream;
    type CaptureAudioStream = AudioStream;
    type StreamMicrophoneStream = ReceiverStream<Result<Empty, Status>>;
    type StreamCameraStream = ReceiverStream<Result<Empty, Status>>;
    type StreamWebcamMediaStream = ReceiverStream<Result<Empty, Status>>;
    type RunOutputDelayProbeStream = ReceiverStream<Result<OutputDelayProbeReply, Status>>;

    async fn stream_keyboard(
        &self,
        req: Request<tonic::Streaming<KeyboardReport>>,
    ) -> Result<Response<Self::StreamKeyboardStream>, Status> {
        let rpc_id = runtime_support::next_stream_id();
        info!(rpc_id, "⌨️ stream_keyboard opened");
        let (tx, rx) = tokio::sync::mpsc::channel(32);
        let kb = self.kb.clone();
        let ms = self.ms.clone();
        let kb_path = hid_endpoint(0);
        let ms_path = hid_endpoint(1);
        let gadget = self.gadget.clone();
        let did_cycle = self.did_cycle.clone();
        let session_lease = self.capture_power.acquire_session().await;
        let report_delay = live_keyboard_report_delay();

        tokio::spawn(async move {
            let _session_lease = session_lease;
            let mut s = req.into_inner();
            while let Some(pkt) = s.next().await.transpose()? {
                if let Err(e) = runtime_support::write_hid_report(&kb, &kb_path, &pkt.data).await {
                    if e.raw_os_error() == Some(libc::EAGAIN) {
                        debug!(rpc_id, "⌨️  write would block (dropped)");
                    } else {
                        warn!(rpc_id, "⌨️  write failed: {e} (dropped)");
                        runtime_support::recover_hid_if_needed(
                            &e,
                            gadget.clone(),
                            kb.clone(),
                            ms.clone(),
                            kb_path.clone(),
                            ms_path.clone(),
                            did_cycle.clone(),
                        )
                        .await;
                    }
                }
                tx.send(Ok(pkt)).await.ok();
                if !report_delay.is_zero() {
                    tokio::time::sleep(report_delay).await;
                }
            }
            info!(rpc_id, "⌨️ stream_keyboard closed");
            Ok::<(), Status>(())
        });

        Ok(Response::new(ReceiverStream::new(rx)))
    }

    async fn stream_mouse(
        &self,
        req: Request<tonic::Streaming<MouseReport>>,
    ) -> Result<Response<Self::StreamMouseStream>, Status> {
        let rpc_id = runtime_support::next_stream_id();
        info!(rpc_id, "🖱️ stream_mouse opened");
        let (tx, rx) = tokio::sync::mpsc::channel(1024);
        let ms = self.ms.clone();
        let kb = self.kb.clone();
        let kb_path = hid_endpoint(0);
        let ms_path = hid_endpoint(1);
        let gadget = self.gadget.clone();
        let did_cycle = self.did_cycle.clone();
        let session_lease = self.capture_power.acquire_session().await;

        tokio::spawn(async move {
            let _session_lease = session_lease;
            let mut s = req.into_inner();
            while let Some(pkt) = s.next().await.transpose()? {
                if let Err(e) = runtime_support::write_hid_report(&ms, &ms_path, &pkt.data).await {
                    if e.raw_os_error() == Some(libc::EAGAIN) {
                        debug!(rpc_id, "🖱️  write would block (dropped)");
                    } else {
                        warn!(rpc_id, "🖱️  write failed: {e} (dropped)");
                        runtime_support::recover_hid_if_needed(
                            &e,
                            gadget.clone(),
                            kb.clone(),
                            ms.clone(),
                            kb_path.clone(),
                            ms_path.clone(),
                            did_cycle.clone(),
                        )
                        .await;
                    }
                }
                tx.send(Ok(pkt)).await.ok();
            }
            info!(rpc_id, "🖱️ stream_mouse closed");
            Ok::<(), Status>(())
        });

        Ok(Response::new(ReceiverStream::new(rx)))
    }

    /// Accept client-bundled webcam and microphone packets on the v2 upstream path.
    async fn stream_webcam_media(
        &self,
        req: Request<tonic::Streaming<UpstreamMediaBundle>>,
    ) -> Result<Response<Self::StreamWebcamMediaStream>, Status> {
        let rpc_id = runtime_support::next_stream_id();
        let camera_cfg = camera::current_camera_config();
        let microphone_lease = self.upstream_media_rt.activate_microphone();
        let camera_lease = self.upstream_media_rt.activate_camera();
        info!(
            rpc_id,
            session_id = camera_lease.session_id,
            camera_generation = camera_lease.generation,
            microphone_generation = microphone_lease.generation,
            output = camera_cfg.output.as_str(),
            codec = camera_cfg.codec.as_str(),
            width = camera_cfg.width,
            height = camera_cfg.height,
            fps = camera_cfg.fps,
            "📦 stream_webcam_media v2 opened"
        );
        let (camera_session_id, relay, _relay_reused) =
            match self.camera_rt.activate(&camera_cfg).await {
                Ok(active) => active,
                Err(err) => {
                    self.upstream_media_rt.close_camera(camera_lease.generation);
                    self.upstream_media_rt.close_microphone(microphone_lease.generation);
                    return Err(err);
                }
            };
        let Some(microphone_sink_permit) = self
            .upstream_media_rt
            .reserve_microphone_sink(microphone_lease.generation)
            .await
        else {
            self.upstream_media_rt.close_camera(camera_lease.generation);
            self.upstream_media_rt.close_microphone(microphone_lease.generation);
            return Err(Status::aborted(
                "v2 bundled media stream superseded before microphone sink became available",
            ));
        };
        let uac_dev = std::env::var("LESAVKA_UAC_DEV").unwrap_or_else(|_| "hw:UAC2Gadget,0".into());
        let mut sink = runtime_support::open_voice_with_retry(&uac_dev)
            .await
            .map_err(|e| {
                self.upstream_media_rt.close_camera(camera_lease.generation);
                self.upstream_media_rt.close_microphone(microphone_lease.generation);
                Status::internal(format!("{e:#}"))
            })?;
        let camera_rt = self.camera_rt.clone();
        let upstream_media_rt = self.upstream_media_rt.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(1);

        tokio::spawn(async move {
            let _microphone_sink_permit = microphone_sink_permit;
            let mut inbound = req.into_inner();
            let mut clock = MediaV2Clock::default();
            let mut last_bundle_session_id = None;
            let mut last_bundle_seq = None;
            let mut video_presented_once = false;
            let mut outcome = "aborted";

            while let Some(bundle_result) = inbound.next().await {
                let mut bundle = match bundle_result {
                    Ok(bundle) => bundle,
                    Err(err) => {
                        warn!(
                            rpc_id,
                            session_id = camera_lease.session_id,
                            "📦 stream_webcam_media v2 inbound error before clean EOF: {err}"
                        );
                        break;
                    }
                };
                if !camera_rt.is_active(camera_session_id)
                    || !upstream_media_rt.is_camera_active(camera_lease.generation)
                    || !upstream_media_rt.is_microphone_active(microphone_lease.generation)
                {
                    outcome = "superseded";
                    break;
                }
                if last_bundle_session_id.is_some_and(|session_id| session_id != bundle.session_id) {
                    warn!(
                        rpc_id,
                        previous_session_id = last_bundle_session_id.unwrap_or_default(),
                        next_session_id = bundle.session_id,
                        "📦 v2 bundled client session changed; resetting local media clock"
                    );
                    clock = MediaV2Clock::default();
                    last_bundle_seq = None;
                }
                last_bundle_session_id = Some(bundle.session_id);
                if last_bundle_seq.is_some_and(|seq| bundle.seq <= seq) {
                    warn!(
                        rpc_id,
                        session_id = camera_lease.session_id,
                        client_bundle_session_id = bundle.session_id,
                        bundle_seq = bundle.seq,
                        previous_bundle_seq = last_bundle_seq.unwrap_or_default(),
                        "📦 v2 dropping duplicate/stale bundled packet"
                    );
                    continue;
                }
                last_bundle_seq = Some(bundle.seq);

                let Some(facts) = summarize_media_v2_bundle(&bundle) else {
                    continue;
                };
                if facts.has_audio && facts.has_video && facts.capture_span_us > MEDIA_V2_MAX_MIXED_CAPTURE_SPAN_US {
                    warn!(
                        rpc_id,
                        session_id = camera_lease.session_id,
                        client_bundle_session_id = bundle.session_id,
                        bundle_seq = bundle.seq,
                        span_ms = facts.capture_span_us / 1000,
                        "📦 v2 dropping mixed bundle with impossible A/V capture span"
                    );
                    continue;
                }
                for audio in &bundle.audio {
                    upstream_media_rt.record_client_timing(
                        UpstreamMediaKind::Microphone,
                        audio_client_timing(audio),
                    );
                }
                if let Some(video) = bundle.video.as_ref() {
                    upstream_media_rt.record_client_timing(
                        UpstreamMediaKind::Camera,
                        video_client_timing(video),
                    );
                }
                let (video_offset_us, audio_offset_us) = upstream_media_rt.playout_offsets();
                let Some(schedule) = media_v2_handoff_schedule(facts, audio_offset_us, video_offset_us) else {
                    if facts.has_video {
                        upstream_media_rt.record_video_freeze(
                            "v2 dropped stale bundled A/V before UVC/UAC handoff",
                        );
                    }
                    warn!(
                        rpc_id,
                        session_id = camera_lease.session_id,
                        client_bundle_session_id = bundle.session_id,
                        bundle_seq = bundle.seq,
                        max_queue_age_ms = facts.max_queue_age_ms,
                        "📦 v2 dropping whole bundle because it is already outside the freshness budget"
                    );
                    continue;
                };
                debug!(
                    rpc_id,
                    session_id = camera_lease.session_id,
                    client_bundle_session_id = bundle.session_id,
                    bundle_seq = bundle.seq,
                    max_queue_age_ms = facts.max_queue_age_ms,
                    common_delay_ms = schedule.common_delay.as_millis(),
                    relative_audio_delay_ms = schedule.relative_audio_delay.as_millis(),
                    relative_video_delay_ms = schedule.relative_video_delay.as_millis(),
                    audio_offset_us,
                    video_offset_us,
                    "📦 v2 scheduled bundled UAC/UVC handoff from one capture clock"
                );

                match (schedule.audio_due_at, schedule.video_due_at) {
                    (Some(audio_due_at), Some(video_due_at)) if audio_due_at <= video_due_at => {
                        push_media_v2_audio(
                            &mut bundle.audio,
                            &mut clock,
                            &mut sink,
                            &upstream_media_rt,
                            audio_due_at,
                        )
                        .await;
                        feed_media_v2_video(
                            bundle.video.take(),
                            &mut clock,
                            &relay,
                            &upstream_media_rt,
                            video_due_at,
                            &mut video_presented_once,
                            rpc_id,
                            camera_lease.session_id,
                            camera_session_id,
                        )
                        .await;
                    }
                    (Some(audio_due_at), Some(video_due_at)) => {
                        feed_media_v2_video(
                            bundle.video.take(),
                            &mut clock,
                            &relay,
                            &upstream_media_rt,
                            video_due_at,
                            &mut video_presented_once,
                            rpc_id,
                            camera_lease.session_id,
                            camera_session_id,
                        )
                        .await;
                        push_media_v2_audio(
                            &mut bundle.audio,
                            &mut clock,
                            &mut sink,
                            &upstream_media_rt,
                            audio_due_at,
                        )
                        .await;
                    }
                    (Some(audio_due_at), None) => {
                        push_media_v2_audio(
                            &mut bundle.audio,
                            &mut clock,
                            &mut sink,
                            &upstream_media_rt,
                            audio_due_at,
                        )
                        .await;
                    }
                    (None, Some(video_due_at)) => {
                        feed_media_v2_video(
                            bundle.video.take(),
                            &mut clock,
                            &relay,
                            &upstream_media_rt,
                            video_due_at,
                            &mut video_presented_once,
                            rpc_id,
                            camera_lease.session_id,
                            camera_session_id,
                        )
                        .await;
                    }
                    (None, None) => {}
                }
            }

            outcome = if outcome == "aborted" { "closed" } else { outcome };
            sink.finish();
            upstream_media_rt.close_camera(camera_lease.generation);
            upstream_media_rt.close_microphone(microphone_lease.generation);
            info!(
                rpc_id,
                session_id = camera_lease.session_id,
                camera_session_id,
                outcome,
                "📦 stream_webcam_media v2 lifecycle ended"
            );
            tx.send(Ok(Empty {})).await.ok();
            Ok::<(), Status>(())
        });

        Ok(Response::new(ReceiverStream::new(rx)))
    }

    /// Generate deterministic media on the server and feed UVC/UAC directly.
    async fn run_output_delay_probe(
        &self,
        req: Request<OutputDelayProbeRequest>,
    ) -> Result<Response<Self::RunOutputDelayProbeStream>, Status> {
        let rpc_id = runtime_support::next_stream_id();
        let request = req.into_inner();
        let camera_cfg = camera::current_camera_config();
        let microphone_lease = self.upstream_media_rt.activate_microphone();
        let camera_lease = self.upstream_media_rt.activate_camera();
        info!(
            rpc_id,
            session_id = camera_lease.session_id,
            camera_generation = camera_lease.generation,
            microphone_generation = microphone_lease.generation,
            output = camera_cfg.output.as_str(),
            codec = camera_cfg.codec.as_str(),
            width = camera_cfg.width,
            height = camera_cfg.height,
            fps = camera_cfg.fps,
            "🧪 server output-delay probe opened"
        );
        let (camera_session_id, relay, _relay_reused) =
            match self.camera_rt.activate(&camera_cfg).await {
                Ok(active) => active,
                Err(err) => {
                    self.upstream_media_rt.close_camera(camera_lease.generation);
                    self.upstream_media_rt.close_microphone(microphone_lease.generation);
                    return Err(err);
                }
            };
        let Some(microphone_sink_permit) = self
            .upstream_media_rt
            .reserve_microphone_sink(microphone_lease.generation)
            .await
        else {
            self.upstream_media_rt.close_camera(camera_lease.generation);
            self.upstream_media_rt.close_microphone(microphone_lease.generation);
            return Err(Status::aborted(
                "output-delay probe superseded before microphone sink became available",
            ));
        };
        let uac_dev = std::env::var("LESAVKA_UAC_DEV").unwrap_or_else(|_| "hw:UAC2Gadget,0".into());
        let mut sink = runtime_support::open_voice_with_retry(&uac_dev)
            .await
            .map_err(|e| {
                self.upstream_media_rt.close_camera(camera_lease.generation);
                self.upstream_media_rt.close_microphone(microphone_lease.generation);
                Status::internal(format!("{e:#}"))
            })?;
        let camera_rt = self.camera_rt.clone();
        let upstream_media_rt = self.upstream_media_rt.clone();
        let (tx, rx) = tokio::sync::mpsc::channel(1);

        tokio::spawn(async move {
            let _microphone_sink_permit = microphone_sink_permit;
            let result = if !camera_rt.is_active(camera_session_id)
                || !upstream_media_rt.is_camera_active(camera_lease.generation)
                || !upstream_media_rt.is_microphone_active(microphone_lease.generation)
            {
                Err(anyhow::anyhow!("output-delay probe superseded before start"))
            } else {
                lesavka_server::output_delay_probe::run_server_output_delay_probe(
                    relay,
                    &mut sink,
                    &camera_cfg,
                    &request,
                )
                .await
            };
            upstream_media_rt.close_camera(camera_lease.generation);
            upstream_media_rt.close_microphone(microphone_lease.generation);
            match result {
                Ok(summary) => {
                    let detail = format!(
                        "server-generated UVC/UAC output-delay probe complete: video_frames={} audio_packets={} events={}",
                        summary.video_frames, summary.audio_packets, summary.event_count
                    );
                    info!(
                        rpc_id,
                        session_id = camera_lease.session_id,
                        camera_session_id,
                        detail,
                        "🧪 server output-delay probe closed"
                    );
                    tx.send(Ok(OutputDelayProbeReply {
                        ok: true,
                        detail,
                        server_timeline_json: summary.timeline_json,
                    }))
                    .await
                    .ok();
                }
                Err(err) => {
                    warn!(
                        rpc_id,
                        session_id = camera_lease.session_id,
                        camera_session_id,
                        "🧪 server output-delay probe failed: {err:#}"
                    );
                    tx.send(Err(Status::internal(format!("{err:#}")))).await.ok();
                }
            }
        });

        Ok(Response::new(ReceiverStream::new(rx)))
    }

    /// Accept synthetic upstream microphone packets without ALSA hardware.
    async fn stream_microphone(
        &self,
        req: Request<tonic::Streaming<AudioPacket>>,
    ) -> Result<Response<Self::StreamMicrophoneStream>, Status> {
        let rpc_id = runtime_support::next_stream_id();
        let lease = self.upstream_media_rt.activate_microphone();
        info!(rpc_id, session_id = lease.session_id, "🎤 stream_microphone opened");
        let Some(microphone_sink_permit) = self
            .upstream_media_rt
            .reserve_microphone_sink(lease.generation)
            .await
        else {
            info!(
                rpc_id,
                session_id = lease.session_id,
                "🎤 stream_microphone stood down before the sink became available"
            );
            self.upstream_media_rt.close_microphone(lease.generation);
            return Err(Status::aborted(
                "microphone stream superseded before sink became available",
            ));
        };
        let uac_dev = std::env::var("LESAVKA_UAC_DEV").unwrap_or_else(|_| "hw:UAC2Gadget,0".into());
        info!(%uac_dev, "🎤 stream_microphone using UAC sink");
        let mut sink = runtime_support::open_voice_with_retry(&uac_dev)
            .await
            .map_err(|e| {
                self.upstream_media_rt.close_microphone(lease.generation);
                Status::internal(format!("{e:#}"))
            })?;

        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let upstream_media_rt = self.upstream_media_rt.clone();

        tokio::spawn(async move {
            let _microphone_sink_permit = microphone_sink_permit;
            let mut cleanup = UpstreamStreamCleanup::microphone(
                upstream_media_rt.clone(),
                lease.generation,
                rpc_id,
                lease.session_id,
            );
            let mut inbound = req.into_inner();
            let mut pending = std::collections::VecDeque::new();
            let mut inbound_closed = false;
            let stale_drop_budget = upstream_stale_drop_budget();
            static CNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

            'microphone_loop: loop {
                if !upstream_media_rt.is_microphone_active(lease.generation) {
                    info!(rpc_id, session_id = lease.session_id, "🎤 stream_microphone session superseded");
                    cleanup.mark_superseded();
                    break;
                }
                if !inbound_closed {
                    let next_packet = tokio::select! {
                        packet = inbound.next() => Some(packet),
                        _ = tokio::time::sleep(Duration::from_millis(50)) => None,
                    };
                    if let Some(next_packet) = next_packet {
                        match next_packet.transpose() {
                            Ok(Some(pkt)) => {
                                upstream_media_rt.record_client_timing(
                                    UpstreamMediaKind::Microphone,
                                    audio_client_timing(&pkt),
                                );
                                pending.push_back(pkt);
                                let coalesced = retain_freshest_audio_packet(&mut pending);
                                if coalesced > 0 {
                                    tracing::debug!(
                                        rpc_id,
                                        session_id = lease.session_id,
                                        dropped = coalesced,
                                        "🎤 coalesced stale upstream audio backlog down to the freshest chunk"
                                    );
                                }
                            }
                            Ok(None) => inbound_closed = true,
                            Err(err) => {
                                cleanup.mark_aborted();
                                warn!(
                                    rpc_id,
                                    session_id = lease.session_id,
                                    "🎤 stream_microphone inbound error before clean EOF: {err}"
                                );
                                break;
                            }
                        }
                    }
                }
                let Some(mut pkt) = pending.pop_front() else {
                    if inbound_closed {
                        cleanup.mark_closed();
                        break;
                    }
                    continue;
                };
                let plan = match upstream_media_rt.plan_audio_pts(pkt.pts) {
                    lesavka_server::upstream_media_runtime::UpstreamPlanDecision::AwaitingPair => {
                        if inbound_closed {
                            tracing::debug!(
                                rpc_id,
                                session_id = lease.session_id,
                                pts = pkt.pts,
                                "🎤 dropping trailing upstream audio because no paired video arrived before stream close"
                            );
                            continue;
                        }
                        pending.push_front(pkt);
                        continue;
                    }
                    lesavka_server::upstream_media_runtime::UpstreamPlanDecision::DropBeforeOverlap => {
                        continue;
                    }
                    lesavka_server::upstream_media_runtime::UpstreamPlanDecision::DropStale(reason) => {
                        tracing::warn!(
                            rpc_id,
                            session_id = lease.session_id,
                            pts = pkt.pts,
                            reason,
                            "🎤 upstream audio packet dropped by authoritative freshness planner"
                        );
                        continue;
                    }
                    lesavka_server::upstream_media_runtime::UpstreamPlanDecision::StartupFailed(reason) => {
                        tracing::error!(
                            rpc_id,
                            session_id = lease.session_id,
                            reason,
                            "🎤 upstream audio startup failed"
                        );
                        cleanup.mark_aborted();
                        break;
                    }
                    lesavka_server::upstream_media_runtime::UpstreamPlanDecision::Play(plan) => plan,
                };
                if plan.late_by > stale_drop_budget {
                    tracing::warn!(
                        rpc_id,
                        session_id = lease.session_id,
                        late_by_ms = plan.late_by.as_millis(),
                        pts = plan.local_pts_us,
                        "🎤 upstream audio packet dropped after missing its freshness budget"
                    );
                    continue;
                }
                while tokio::time::Instant::now() < plan.due_at {
                    let sleep_until_due = tokio::time::sleep_until(plan.due_at);
                    tokio::pin!(sleep_until_due);
                    tokio::select! {
                        _ = &mut sleep_until_due => break,
                        next_packet = inbound.next(), if !inbound_closed => {
                            match next_packet.transpose() {
                                Ok(Some(next_pkt)) => {
                                    upstream_media_rt.record_client_timing(
                                        UpstreamMediaKind::Microphone,
                                        audio_client_timing(&next_pkt),
                                    );
                                    pending.push_back(next_pkt);
                                    let coalesced = retain_freshest_audio_packet(&mut pending);
                                    if coalesced > 0 {
                                        tracing::debug!(
                                            rpc_id,
                                            session_id = lease.session_id,
                                            dropped = coalesced,
                                            "🎤 coalesced stale upstream audio while waiting for scheduled playout"
                                        );
                                    }
                                }
                                Ok(None) => inbound_closed = true,
                                Err(err) => {
                                    cleanup.mark_aborted();
                                    warn!(
                                        rpc_id,
                                        session_id = lease.session_id,
                                        "🎤 stream_microphone inbound error before clean EOF: {err}"
                                    );
                                    break 'microphone_loop;
                                }
                            }
                        }
                    }
                }
                let actual_late_by = tokio::time::Instant::now()
                    .checked_duration_since(plan.due_at)
                    .unwrap_or_default();
                if actual_late_by > stale_drop_budget {
                    tracing::warn!(
                        rpc_id,
                        session_id = lease.session_id,
                        late_by_ms = actual_late_by.as_millis(),
                        pts = plan.local_pts_us,
                        "🎤 upstream audio packet dropped after waking too late for fresh playout"
                    );
                    continue;
                }
                pkt.pts = plan.local_pts_us;
                let n = CNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if n < 5 || n.is_multiple_of(3_000) {
                    tracing::info!(rpc_id, "🎤⬇ srv  pkt#{n}  {} bytes", pkt.data.len());
                }
                sink.push(&pkt);
                upstream_media_rt.mark_audio_presented(pkt.pts, plan.due_at);
            }
            sink.finish(); // flush on EOS
            let _ = tx.send(Ok(Empty {})).await;
            Ok::<(), Status>(())
        });

        Ok(Response::new(ReceiverStream::new(rx)))
    }

    /// Accept synthetic upstream webcam packets without UVC/HDMI hardware.
    async fn stream_camera(
        &self,
        req: Request<tonic::Streaming<VideoPacket>>,
    ) -> Result<Response<Self::StreamCameraStream>, Status> {
        let rpc_id = runtime_support::next_stream_id();
        let cfg = camera::current_camera_config();
        info!(
            rpc_id,
            output = cfg.output.as_str(),
            codec = cfg.codec.as_str(),
            width = cfg.width,
            height = cfg.height,
            fps = cfg.fps,
            hdmi = cfg.hdmi.as_ref().map(|h| h.name.as_str()).unwrap_or("none"),
            "🎥 stream_camera output selected"
        );

        let upstream_lease = self.upstream_media_rt.activate_camera();
        let (camera_session_id, relay, _relay_reused) = self.camera_rt.activate(&cfg).await?;
        let camera_rt = self.camera_rt.clone();
        let upstream_media_rt = self.upstream_media_rt.clone();
        info!(
            rpc_id,
            session_id = upstream_lease.session_id,
            camera_session_id,
            "🎥 stream_camera opened"
        );
        let frame_step_us = (1_000_000u64 / u64::from(cfg.fps.max(1))).max(1);

        let (tx, rx) = tokio::sync::mpsc::channel(1);

        tokio::spawn(async move {
            let mut cleanup = UpstreamStreamCleanup::camera(
                upstream_media_rt.clone(),
                upstream_lease.generation,
                rpc_id,
                upstream_lease.session_id,
                camera_session_id,
            );
            let mut s = req.into_inner();
            let mut pending = std::collections::VecDeque::new();
            let mut inbound_closed = false;
            let stale_drop_budget = upstream_stale_drop_budget();
            let mut startup_video_settled = false;
            'camera_loop: loop {
                if !camera_rt.is_active(camera_session_id)
                    || !upstream_media_rt.is_camera_active(upstream_lease.generation)
                {
                    info!(
                        rpc_id,
                        session_id = upstream_lease.session_id,
                        camera_session_id,
                        "🎥 stream_camera session superseded"
                    );
                    cleanup.mark_superseded();
                    break;
                }
                if !inbound_closed {
                    let next_packet = tokio::select! {
                        packet = s.next() => Some(packet),
                        _ = tokio::time::sleep(Duration::from_millis(50)) => None,
                    };
                    if let Some(next_packet) = next_packet {
                        match next_packet.transpose() {
                            Ok(Some(pkt)) => {
                                enqueue_pending_upstream_video_packet(
                                    &upstream_media_rt,
                                    &mut pending,
                                    pkt,
                                    rpc_id,
                                    upstream_lease.session_id,
                                    camera_session_id,
                                    "poll",
                                );
                            }
                            Ok(None) => inbound_closed = true,
                            Err(err) => {
                                cleanup.mark_aborted();
                                warn!(
                                    rpc_id,
                                    session_id = upstream_lease.session_id,
                                    camera_session_id,
                                    "🎥 stream_camera inbound error before clean EOF: {err}"
                                );
                                break 'camera_loop;
                            }
                        }
                    }
                }
                let Some(mut pkt) = pending.pop_front() else {
                    if inbound_closed {
                        cleanup.mark_closed();
                        break;
                    }
                    continue;
                };
                let plan = match upstream_media_rt.plan_video_pts(pkt.pts, frame_step_us) {
                    lesavka_server::upstream_media_runtime::UpstreamPlanDecision::AwaitingPair => {
                        if inbound_closed {
                            tracing::debug!(
                                rpc_id,
                                session_id = upstream_lease.session_id,
                                camera_session_id,
                                pts = pkt.pts,
                                "🎥 dropping trailing upstream video frame because no paired audio arrived before stream close"
                            );
                            continue;
                        }
                        pending.push_front(pkt);
                        continue;
                    }
                    lesavka_server::upstream_media_runtime::UpstreamPlanDecision::DropBeforeOverlap => {
                        continue;
                    }
                    lesavka_server::upstream_media_runtime::UpstreamPlanDecision::DropStale(reason) => {
                        tracing::warn!(
                            rpc_id,
                            session_id = upstream_lease.session_id,
                            camera_session_id,
                            pts = pkt.pts,
                            reason,
                            "🎥 upstream video frame dropped by authoritative freshness planner"
                        );
                        continue;
                    }
                    lesavka_server::upstream_media_runtime::UpstreamPlanDecision::StartupFailed(reason) => {
                        tracing::error!(
                            rpc_id,
                            session_id = upstream_lease.session_id,
                            camera_session_id,
                            reason,
                            "🎥 upstream video startup failed"
                        );
                        cleanup.mark_aborted();
                        break;
                    }
                    lesavka_server::upstream_media_runtime::UpstreamPlanDecision::Play(plan) => plan,
                };
                let mut audio_master_wait = std::pin::pin!(
                    upstream_media_rt.wait_for_audio_master(plan.local_pts_us, plan.due_at)
                );
                let audio_master_ready = loop {
                    tokio::select! {
                        ready = &mut audio_master_wait => break ready,
                        next_packet = s.next(), if !inbound_closed => {
                            match next_packet.transpose() {
                                Ok(Some(next_pkt)) => {
                                    enqueue_pending_upstream_video_packet(
                                        &upstream_media_rt,
                                        &mut pending,
                                        next_pkt,
                                        rpc_id,
                                        upstream_lease.session_id,
                                        camera_session_id,
                                        "audio-master-wait",
                                    );
                                }
                                Ok(None) => inbound_closed = true,
                                Err(err) => {
                                    cleanup.mark_aborted();
                                    warn!(
                                        rpc_id,
                                        session_id = upstream_lease.session_id,
                                        camera_session_id,
                                        "🎥 stream_camera inbound error while waiting for audio master: {err}"
                                    );
                                    break 'camera_loop;
                                }
                            }
                        }
                    }
                };
                if !audio_master_ready {
                    upstream_media_rt.record_video_freeze(
                        "video froze because audio master did not reach the frame timestamp",
                    );
                    tracing::warn!(
                        rpc_id,
                        session_id = upstream_lease.session_id,
                        camera_session_id,
                        pts = plan.local_pts_us,
                        "🎥 upstream video frame dropped because the audio master never caught up inside the pairing window"
                    );
                    continue;
                }
                if plan.late_by > stale_drop_budget {
                    let coalesced = retain_freshest_video_packet(&mut pending);
                    if startup_video_settled {
                        tracing::warn!(
                            rpc_id,
                            session_id = upstream_lease.session_id,
                            camera_session_id,
                            late_by_ms = plan.late_by.as_millis(),
                            pts = plan.local_pts_us,
                            dropped_pending = coalesced,
                            "🎥 upstream video frame dropped after missing its freshness budget"
                        );
                    } else {
                        tracing::debug!(
                            rpc_id,
                            session_id = upstream_lease.session_id,
                            camera_session_id,
                            late_by_ms = plan.late_by.as_millis(),
                            pts = plan.local_pts_us,
                            dropped_pending = coalesced,
                            "🎥 dropping startup-stale upstream video until the playout window settles"
                        );
                    }
                    continue;
                }
                let sleep_until_due = tokio::time::sleep_until(plan.due_at);
                tokio::pin!(sleep_until_due);
                loop {
                    tokio::select! {
                        _ = &mut sleep_until_due => break,
                        next_packet = s.next(), if !inbound_closed => {
                            match next_packet.transpose() {
                                Ok(Some(next_pkt)) => {
                                    enqueue_pending_upstream_video_packet(
                                        &upstream_media_rt,
                                        &mut pending,
                                        next_pkt,
                                        rpc_id,
                                        upstream_lease.session_id,
                                        camera_session_id,
                                        "due-wait",
                                    );
                                }
                                Ok(None) => inbound_closed = true,
                                Err(err) => {
                                    cleanup.mark_aborted();
                                    warn!(
                                        rpc_id,
                                        session_id = upstream_lease.session_id,
                                        camera_session_id,
                                        "🎥 stream_camera inbound error while waiting for frame due time: {err}"
                                    );
                                    break 'camera_loop;
                                }
                            }
                        }
                    }
                }
                let actual_late_by = tokio::time::Instant::now()
                    .checked_duration_since(plan.due_at)
                    .unwrap_or_default();
                if actual_late_by > stale_drop_budget {
                    tracing::debug!(
                        rpc_id,
                        session_id = upstream_lease.session_id,
                        camera_session_id,
                        late_by_ms = actual_late_by.as_millis(),
                        pts = plan.local_pts_us,
                        "🎥 emitting video after waiting for the audio master to preserve sync"
                    );
                }
                pkt.pts = plan.local_pts_us;
                startup_video_settled = true;
                let presented_pts = pkt.pts;
                relay.feed(pkt); // ← all logging inside video.rs
                upstream_media_rt.mark_video_presented(presented_pts, plan.due_at);
            }
            tx.send(Ok(Empty {})).await.ok();
            Ok::<(), Status>(())
        });

        Ok(Response::new(ReceiverStream::new(rx)))
    }

    async fn capture_video(
        &self,
        req: Request<MonitorRequest>,
    ) -> Result<Response<Self::CaptureVideoStream>, Status> {
        self.capture_video_reply(req.into_inner()).await
    }

    async fn capture_audio(
        &self,
        req: Request<MonitorRequest>,
    ) -> Result<Response<Self::CaptureAudioStream>, Status> {
        let rpc_id = runtime_support::next_stream_id();
        // Only one speaker stream for now; both 0/1 → same ALSA dev.
        let _id = req.into_inner().id;
        // Allow override (`LESAVKA_ALSA_DEV=hw:2,0` for debugging).
        let dev = std::env::var("LESAVKA_ALSA_DEV").unwrap_or_else(|_| "hw:UAC2Gadget,0".into());
        info!(rpc_id, %dev, "🔊 capture_audio opened");

        let s = runtime_support::open_ear_with_retry(&dev, 0)
            .await
            .map_err(|e| remote_audio_status(format!("{e:#}")))?;

        Ok(Response::new(Box::pin(s)))
    }

    async fn paste_text(&self, req: Request<PasteRequest>) -> Result<Response<PasteReply>, Status> {
        self.paste_text_reply(req).await
    }

    async fn recover_usb(&self, _req: Request<Empty>) -> ResetReply { self.recover_usb_reply().await }
    async fn recover_uac(&self, _req: Request<Empty>) -> ResetReply { self.recover_uac_reply().await }
    async fn recover_uvc(&self, _req: Request<Empty>) -> ResetReply { self.recover_uvc_reply().await }
    async fn reset_usb(&self, _req: Request<Empty>) -> ResetReply { self.reset_usb_reply().await }

    async fn get_capture_power(
        &self,
        _req: Request<Empty>,
    ) -> Result<Response<CapturePowerState>, Status> {
        self.get_capture_power_reply().await
    }

    async fn set_capture_power(
        &self,
        req: Request<SetCapturePowerRequest>,
    ) -> Result<Response<CapturePowerState>, Status> {
        self.set_capture_power_reply(req).await
    }

    async fn get_calibration(
        &self,
        _req: Request<Empty>,
    ) -> Result<Response<CalibrationState>, Status> {
        self.get_calibration_reply().await
    }

    async fn calibrate(
        &self,
        req: Request<CalibrationRequest>,
    ) -> Result<Response<CalibrationState>, Status> {
        self.calibrate_reply(req).await
    }

    async fn get_upstream_sync(
        &self,
        _req: Request<Empty>,
    ) -> Result<Response<UpstreamSyncState>, Status> {
        self.get_upstream_sync_reply().await
    }
}

#[cfg(test)]
include!("relay_service_tests.rs");
