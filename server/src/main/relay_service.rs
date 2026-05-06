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
/// Keeps `summarize_media_v2_bundle` explicit because it sits on relay RPC orchestration, where hardware failures must surface without stopping the server.
/// Inputs are the typed parameters; output is the return value or side effect.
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
/// Keeps `packet_audio_capture_pts_us` explicit because it sits on relay RPC orchestration, where hardware failures must surface without stopping the server.
/// Inputs are the typed parameters; output is the return value or side effect.
fn packet_audio_capture_pts_us(packet: &AudioPacket) -> u64 {
    if packet.client_capture_pts_us == 0 {
        packet.pts
    } else {
        packet.client_capture_pts_us
    }
}

#[cfg(not(coverage))]
/// Keeps `packet_video_capture_pts_us` explicit because it sits on relay RPC orchestration, where hardware failures must surface without stopping the server.
/// Inputs are the typed parameters; output is the return value or side effect.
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
/// Keeps `media_v2_handoff_schedule` explicit because it sits on relay RPC orchestration, where hardware failures must surface without stopping the server.
/// Inputs are the typed parameters; output is the return value or side effect.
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
/// Keeps `sleep_until_media_v2` explicit because it sits on relay RPC orchestration, where hardware failures must surface without stopping the server.
/// Inputs are the typed parameters; output is the return value or side effect.
async fn sleep_until_media_v2(due_at: tokio::time::Instant) {
    if due_at > tokio::time::Instant::now() {
        tokio::time::sleep_until(due_at).await;
    }
}

#[cfg(not(coverage))]
/// Keeps `push_media_v2_audio` explicit because it sits on relay RPC orchestration, where hardware failures must surface without stopping the server.
/// Inputs are the typed parameters; output is the return value or side effect.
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
/// Keeps `feed_media_v2_video` explicit because it sits on relay RPC orchestration, where hardware failures must surface without stopping the server.
/// Inputs are the typed parameters; output is the return value or side effect.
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
include!("relay_service/input_stream_rpc.rs");
#[cfg(not(coverage))]
include!("relay_service/upstream_media_rpc.rs");
#[cfg(not(coverage))]
include!("relay_service/output_delay_probe_rpc.rs");
#[cfg(not(coverage))]
include!("relay_service/microphone_stream_rpc.rs");
#[cfg(not(coverage))]
include!("relay_service/camera_stream_rpc.rs");
#[cfg(not(coverage))]
include!("relay_service/state_control_rpc.rs");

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
        self.stream_keyboard_rpc(req).await
    }

    async fn stream_mouse(
        &self,
        req: Request<tonic::Streaming<MouseReport>>,
    ) -> Result<Response<Self::StreamMouseStream>, Status> {
        self.stream_mouse_rpc(req).await
    }

    async fn stream_webcam_media(
        &self,
        req: Request<tonic::Streaming<UpstreamMediaBundle>>,
    ) -> Result<Response<Self::StreamWebcamMediaStream>, Status> {
        self.stream_webcam_media_rpc(req).await
    }

    async fn run_output_delay_probe(
        &self,
        req: Request<OutputDelayProbeRequest>,
    ) -> Result<Response<Self::RunOutputDelayProbeStream>, Status> {
        self.run_output_delay_probe_rpc(req).await
    }

    async fn stream_microphone(
        &self,
        req: Request<tonic::Streaming<AudioPacket>>,
    ) -> Result<Response<Self::StreamMicrophoneStream>, Status> {
        self.stream_microphone_rpc(req).await
    }

    async fn stream_camera(
        &self,
        req: Request<tonic::Streaming<VideoPacket>>,
    ) -> Result<Response<Self::StreamCameraStream>, Status> {
        self.stream_camera_rpc(req).await
    }

    async fn capture_video(
        &self,
        req: Request<MonitorRequest>,
    ) -> Result<Response<Self::CaptureVideoStream>, Status> {
        self.capture_video_rpc(req).await
    }

    async fn capture_audio(
        &self,
        req: Request<MonitorRequest>,
    ) -> Result<Response<Self::CaptureAudioStream>, Status> {
        self.capture_audio_rpc(req).await
    }

    async fn paste_text(&self, req: Request<PasteRequest>) -> Result<Response<PasteReply>, Status> {
        self.paste_text_rpc(req).await
    }

    async fn recover_usb(&self, req: Request<Empty>) -> ResetReply {
        self.recover_usb_rpc(req).await
    }

    async fn recover_uac(&self, req: Request<Empty>) -> ResetReply {
        self.recover_uac_rpc(req).await
    }

    async fn recover_uvc(&self, req: Request<Empty>) -> ResetReply {
        self.recover_uvc_rpc(req).await
    }

    async fn reset_usb(&self, req: Request<Empty>) -> ResetReply {
        self.reset_usb_rpc(req).await
    }

    async fn get_capture_power(
        &self,
        req: Request<Empty>,
    ) -> Result<Response<CapturePowerState>, Status> {
        self.get_capture_power_rpc(req).await
    }

    async fn set_capture_power(
        &self,
        req: Request<SetCapturePowerRequest>,
    ) -> Result<Response<CapturePowerState>, Status> {
        self.set_capture_power_rpc(req).await
    }

    async fn get_calibration(
        &self,
        req: Request<Empty>,
    ) -> Result<Response<CalibrationState>, Status> {
        self.get_calibration_rpc(req).await
    }

    async fn calibrate(
        &self,
        req: Request<CalibrationRequest>,
    ) -> Result<Response<CalibrationState>, Status> {
        self.calibrate_rpc(req).await
    }

    async fn get_upstream_sync(
        &self,
        req: Request<Empty>,
    ) -> Result<Response<UpstreamSyncState>, Status> {
        self.get_upstream_sync_rpc(req).await
    }
}

#[cfg(test)]
include!("relay_service_tests.rs");
