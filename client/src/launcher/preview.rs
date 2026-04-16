#[cfg(not(coverage))]
use anyhow::{Context, Result};
#[cfg(not(coverage))]
use gstreamer as gst;
#[cfg(not(coverage))]
use gstreamer::prelude::{Cast, ElementExt, GstBinExt};
#[cfg(not(coverage))]
use gstreamer_app as gst_app;
#[cfg(not(coverage))]
use gtk::prelude::WidgetExt;
#[cfg(not(coverage))]
use gtk::{gdk, glib};
#[cfg(not(coverage))]
use lesavka_common::lesavka::{MonitorRequest, VideoPacket, relay_client::RelayClient};
#[cfg(not(coverage))]
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[cfg(not(coverage))]
use std::sync::{Arc, Mutex};
#[cfg(not(coverage))]
use std::time::Duration;
#[cfg(not(coverage))]
use tonic::{Request, transport::Channel};
#[cfg(not(coverage))]
use tracing::{debug, warn};

#[cfg(not(coverage))]
const PREVIEW_WIDTH: i32 = 640;
#[cfg(not(coverage))]
const PREVIEW_HEIGHT: i32 = 360;
#[cfg(not(coverage))]
const DEFAULT_EYE_SOURCE_WIDTH: i32 = 1920;
#[cfg(not(coverage))]
const DEFAULT_EYE_SOURCE_HEIGHT: i32 = 1080;
#[cfg(not(coverage))]
const PREVIEW_IDLE_STATUS: &str = "Connect relay to preview.";

#[cfg(not(coverage))]
pub struct LauncherPreview {
    server_addr: Arc<Mutex<String>>,
    log_sink: Arc<Mutex<Option<std::sync::mpsc::Sender<String>>>>,
    inline_feeds: Arc<Mutex<[PreviewFeed; 2]>>,
    window_feeds: Arc<Mutex<[PreviewFeed; 2]>>,
}

#[cfg(not(coverage))]
#[derive(Clone)]
pub struct PreviewBinding {
    enabled: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    active_bindings: Arc<AtomicUsize>,
}

#[cfg(not(coverage))]
#[derive(Clone, Copy, Debug)]
pub enum PreviewSurface {
    Inline,
    Window,
}

#[cfg(not(coverage))]
#[derive(Clone, Copy, Debug)]
struct PreviewProfile {
    display_width: i32,
    display_height: i32,
    requested_width: i32,
    requested_height: i32,
    requested_fps: u32,
    max_bitrate_kbit: u32,
}

#[cfg(not(coverage))]
impl PreviewSurface {
    fn profile(self) -> PreviewProfile {
        match self {
            Self::Inline => PreviewProfile {
                display_width: preview_dimension("LESAVKA_PREVIEW_WIDTH", PREVIEW_WIDTH),
                display_height: preview_dimension("LESAVKA_PREVIEW_HEIGHT", PREVIEW_HEIGHT),
                requested_width: preview_dimension(
                    "LESAVKA_PREVIEW_REQUEST_WIDTH",
                    DEFAULT_EYE_SOURCE_WIDTH,
                ),
                requested_height: preview_dimension(
                    "LESAVKA_PREVIEW_REQUEST_HEIGHT",
                    DEFAULT_EYE_SOURCE_HEIGHT,
                ),
                requested_fps: preview_bitrate("LESAVKA_PREVIEW_REQUEST_FPS", 30),
                max_bitrate_kbit: preview_bitrate("LESAVKA_PREVIEW_MAX_KBIT", 12_000),
            },
            Self::Window => PreviewProfile {
                display_width: preview_dimension("LESAVKA_BREAKOUT_PREVIEW_WIDTH", 1280),
                display_height: preview_dimension("LESAVKA_BREAKOUT_PREVIEW_HEIGHT", 720),
                requested_width: preview_dimension(
                    "LESAVKA_BREAKOUT_REQUEST_WIDTH",
                    DEFAULT_EYE_SOURCE_WIDTH,
                ),
                requested_height: preview_dimension(
                    "LESAVKA_BREAKOUT_REQUEST_HEIGHT",
                    DEFAULT_EYE_SOURCE_HEIGHT,
                ),
                requested_fps: preview_bitrate("LESAVKA_BREAKOUT_REQUEST_FPS", 30),
                max_bitrate_kbit: preview_bitrate("LESAVKA_BREAKOUT_PREVIEW_MAX_KBIT", 12_000),
            },
        }
    }
}

#[cfg(not(coverage))]
impl LauncherPreview {
    pub fn new(server_addr: String) -> Result<Self> {
        gst::init().context("initialising preview gstreamer")?;
        let server_addr = Arc::new(Mutex::new(server_addr));
        let log_sink = Arc::new(Mutex::new(None));
        let inline_feeds = Arc::new(Mutex::new([
            PreviewFeed::spawn(
                Arc::clone(&server_addr),
                0,
                PreviewSurface::Inline.profile(),
                Arc::clone(&log_sink),
            )?,
            PreviewFeed::spawn(
                Arc::clone(&server_addr),
                1,
                PreviewSurface::Inline.profile(),
                Arc::clone(&log_sink),
            )?,
        ]));
        let window_feeds = Arc::new(Mutex::new([
            PreviewFeed::spawn(
                Arc::clone(&server_addr),
                0,
                PreviewSurface::Window.profile(),
                Arc::clone(&log_sink),
            )?,
            PreviewFeed::spawn(
                Arc::clone(&server_addr),
                1,
                PreviewSurface::Window.profile(),
                Arc::clone(&log_sink),
            )?,
        ]));
        Ok(Self {
            server_addr: Arc::clone(&server_addr),
            log_sink: Arc::clone(&log_sink),
            inline_feeds,
            window_feeds,
        })
    }

    pub fn set_log_sink(&self, tx: std::sync::mpsc::Sender<String>) {
        if let Ok(mut slot) = self.log_sink.lock() {
            *slot = Some(tx);
        }
    }

    pub fn set_server_addr(&self, server_addr: String) {
        if let Ok(mut slot) = self.server_addr.lock() {
            *slot = server_addr;
        }
    }

    pub fn set_session_active(&self, active: bool) {
        if let Ok(feeds) = self.inline_feeds.lock() {
            for feed in feeds.iter() {
                feed.set_active(active);
            }
        }
        if let Ok(feeds) = self.window_feeds.lock() {
            for feed in feeds.iter() {
                feed.set_active(active);
            }
        }
    }

    pub fn install_on_picture(
        &self,
        monitor_id: usize,
        surface: PreviewSurface,
        picture: &gtk::Picture,
        status_label: &gtk::Label,
    ) -> Option<PreviewBinding> {
        match surface {
            PreviewSurface::Inline => self
                .inline_feeds
                .lock()
                .ok()
                .and_then(|feeds| feeds.get(monitor_id).cloned())
                .map(|feed| feed.install_on_picture(picture, status_label)),
            PreviewSurface::Window => self
                .window_feeds
                .lock()
                .ok()
                .and_then(|feeds| feeds.get(monitor_id).cloned())
                .map(|feed| feed.install_on_picture(picture, status_label)),
        }
    }

    pub fn set_capture_profile(
        &self,
        monitor_id: usize,
        requested_width: i32,
        requested_height: i32,
        requested_fps: u32,
        max_bitrate_kbit: u32,
    ) {
        self.rebuild_feed(
            &self.inline_feeds,
            monitor_id,
            Some((
                requested_width,
                requested_height,
                requested_fps,
                max_bitrate_kbit,
            )),
            None,
        );
        self.rebuild_feed(
            &self.window_feeds,
            monitor_id,
            Some((
                requested_width,
                requested_height,
                requested_fps,
                max_bitrate_kbit,
            )),
            None,
        );
    }

    pub fn set_breakout_profile(&self, monitor_id: usize, width: i32, height: i32) {
        self.rebuild_feed(&self.window_feeds, monitor_id, None, Some((width, height)));
    }

    fn rebuild_feed(
        &self,
        feeds: &Arc<Mutex<[PreviewFeed; 2]>>,
        monitor_id: usize,
        requested: Option<(i32, i32, u32, u32)>,
        display: Option<(i32, i32)>,
    ) {
        let Ok(mut feeds) = feeds.lock() else {
            return;
        };
        let Some(existing) = feeds.get(monitor_id).cloned() else {
            return;
        };
        let was_active = existing.is_active();
        let mut profile = existing.profile();
        if let Some((requested_width, requested_height, requested_fps, max_bitrate_kbit)) =
            requested
        {
            profile.requested_width = requested_width.max(2);
            profile.requested_height = requested_height.max(2);
            profile.requested_fps = requested_fps.max(1);
            profile.max_bitrate_kbit = max_bitrate_kbit.max(800);
        }
        if let Some((display_width, display_height)) = display {
            profile.display_width = display_width.max(2);
            profile.display_height = display_height.max(2);
        }
        match PreviewFeed::spawn(
            Arc::clone(&self.server_addr),
            monitor_id as u32,
            profile,
            Arc::clone(&self.log_sink),
        ) {
            Ok(feed) => {
                if was_active {
                    feed.set_active(true);
                }
                existing.shutdown();
                feeds[monitor_id] = feed;
            }
            Err(err) => {
                warn!(monitor_id, ?err, "could not rebuild preview feed");
            }
        }
    }
}

#[cfg(not(coverage))]
impl PreviewBinding {
    pub fn set_enabled(&self, enabled: bool) {
        let was_enabled = self.enabled.swap(enabled, Ordering::AcqRel);
        match (was_enabled, enabled) {
            (false, true) => {
                self.active_bindings.fetch_add(1, Ordering::AcqRel);
            }
            (true, false) => {
                self.active_bindings.fetch_sub(1, Ordering::AcqRel);
            }
            _ => {}
        }
    }

    pub fn close(&self) {
        if !self.alive.swap(false, Ordering::AcqRel) {
            return;
        }
        if self.enabled.swap(false, Ordering::AcqRel) {
            self.active_bindings.fetch_sub(1, Ordering::AcqRel);
        }
    }

    #[cfg(test)]
    pub(crate) fn test_stub() -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(true)),
            alive: Arc::new(AtomicBool::new(true)),
            active_bindings: Arc::new(AtomicUsize::new(1)),
        }
    }
}

#[cfg(not(coverage))]
#[derive(Clone)]
struct PreviewFeed {
    shared: Arc<Mutex<SharedPreviewState>>,
    session_active: Arc<AtomicBool>,
    active_bindings: Arc<AtomicUsize>,
    running: Arc<AtomicBool>,
    profile: PreviewProfile,
}

#[cfg(not(coverage))]
struct SharedPreviewState {
    latest: Option<PreviewFrame>,
    status: String,
    generation: u64,
    clear_picture: bool,
    last_logged_error: Option<String>,
    last_logged_status: Option<String>,
}

#[cfg(not(coverage))]
impl SharedPreviewState {
    fn new() -> Self {
        Self {
            latest: None,
            status: PREVIEW_IDLE_STATUS.to_string(),
            generation: 1,
            clear_picture: true,
            last_logged_error: None,
            last_logged_status: None,
        }
    }

    fn set_status(&mut self, status: impl Into<String>, clear_picture: bool) {
        let status = status.into();
        let changed = self.status != status || clear_picture;
        self.status = status.clone();
        if clear_picture {
            self.latest = None;
            self.clear_picture = true;
        }
        if !looks_like_preview_problem(&status) {
            self.last_logged_error = None;
        }
        if changed {
            self.generation = self.generation.saturating_add(1);
        }
    }

    fn push_frame(&mut self, frame: PreviewFrame) {
        self.latest = Some(frame);
        self.clear_picture = false;
        self.last_logged_error = None;
        if self.status != "Live" {
            self.status = "Live".to_string();
            self.generation = self.generation.saturating_add(1);
        }
    }
}

#[cfg(not(coverage))]
impl PreviewFeed {
    fn spawn(
        server_addr: Arc<Mutex<String>>,
        monitor_id: u32,
        profile: PreviewProfile,
        log_sink: Arc<Mutex<Option<std::sync::mpsc::Sender<String>>>>,
    ) -> Result<Self> {
        let shared = Arc::new(Mutex::new(SharedPreviewState::new()));
        let session_active = Arc::new(AtomicBool::new(false));
        let active_bindings = Arc::new(AtomicUsize::new(0));
        let running = Arc::new(AtomicBool::new(true));
        let shared_state = Arc::clone(&shared);
        let session_active_flag = Arc::clone(&session_active);
        let active_bindings_flag = Arc::clone(&active_bindings);
        let running_flag = Arc::clone(&running);
        std::thread::spawn(move || {
            if let Err(err) = run_preview_feed(
                server_addr,
                monitor_id,
                profile,
                session_active_flag,
                active_bindings_flag,
                running_flag,
                shared_state,
                log_sink,
            ) {
                warn!(monitor_id, ?err, "launcher preview feed exited");
            }
        });
        Ok(Self {
            shared,
            session_active,
            active_bindings,
            running,
            profile,
        })
    }

    fn profile(&self) -> PreviewProfile {
        self.profile
    }

    fn is_active(&self) -> bool {
        self.session_active.load(Ordering::Relaxed)
    }

    fn set_active(&self, active: bool) {
        self.session_active.store(active, Ordering::Relaxed);
        if !active {
            self.replace_status(PREVIEW_IDLE_STATUS, true);
        }
    }

    fn shutdown(&self) {
        self.running.store(false, Ordering::Relaxed);
        self.replace_status(PREVIEW_IDLE_STATUS, true);
    }

    fn replace_status(&self, status: impl Into<String>, clear_picture: bool) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.set_status(status, clear_picture);
        }
    }

    fn install_on_picture(
        &self,
        picture: &gtk::Picture,
        status_label: &gtk::Label,
    ) -> PreviewBinding {
        let picture = picture.clone();
        let status_label = status_label.clone();
        let shared = Arc::clone(&self.shared);
        let enabled = Arc::new(AtomicBool::new(true));
        let alive = Arc::new(AtomicBool::new(true));
        let active_bindings = Arc::clone(&self.active_bindings);
        let enabled_flag = Arc::clone(&enabled);
        let alive_flag = Arc::clone(&alive);
        active_bindings.fetch_add(1, Ordering::AcqRel);
        let mut last_generation = 0_u64;
        glib::timeout_add_local(Duration::from_millis(120), move || {
            if !alive_flag.load(Ordering::Relaxed) {
                return glib::ControlFlow::Break;
            }
            if !enabled_flag.load(Ordering::Relaxed) {
                return glib::ControlFlow::Continue;
            }

            let (frame, status, generation, clear_picture) = match shared.lock() {
                Ok(mut slot) => {
                    let frame = slot.latest.take();
                    let status = slot.status.clone();
                    let generation = slot.generation;
                    let clear_picture = slot.clear_picture;
                    slot.clear_picture = false;
                    (frame, status, generation, clear_picture)
                }
                Err(_) => return glib::ControlFlow::Continue,
            };

            if clear_picture {
                picture.set_paintable(Option::<&gdk::Paintable>::None);
            }
            if let Some(frame) = frame {
                let bytes = glib::Bytes::from_owned(frame.rgba);
                let texture = gdk::MemoryTexture::new(
                    frame.width,
                    frame.height,
                    gdk::MemoryFormat::R8g8b8a8,
                    &bytes,
                    frame.stride,
                );
                picture.set_paintable(Some(&texture));
            }
            if generation != last_generation {
                status_label.set_text(&status);
                status_label.set_tooltip_text(Some(&status));
                last_generation = generation;
            }
            glib::ControlFlow::Continue
        });
        PreviewBinding {
            enabled,
            alive,
            active_bindings,
        }
    }
}

#[cfg(not(coverage))]
struct PreviewFrame {
    width: i32,
    height: i32,
    stride: usize,
    rgba: Vec<u8>,
}

#[cfg(not(coverage))]
fn run_preview_feed(
    server_addr: Arc<Mutex<String>>,
    monitor_id: u32,
    profile: PreviewProfile,
    session_active: Arc<AtomicBool>,
    active_bindings: Arc<AtomicUsize>,
    running: Arc<AtomicBool>,
    shared: Arc<Mutex<SharedPreviewState>>,
    log_sink: Arc<Mutex<Option<std::sync::mpsc::Sender<String>>>>,
) -> Result<()> {
    let (pipeline, appsrc, appsink) = build_preview_pipeline(profile)?;
    pipeline
        .set_state(gst::State::Playing)
        .context("starting launcher preview pipeline")?;

    {
        let shared = Arc::clone(&shared);
        let appsink = appsink.clone();
        let running = Arc::clone(&running);
        std::thread::spawn(move || {
            loop {
                if !running.load(Ordering::Relaxed) {
                    break;
                }
                if let Some(sample) = appsink.try_pull_sample(gst::ClockTime::from_mseconds(250)) {
                    if let Some(frame) = sample_to_frame(&sample) {
                        if let Ok(mut slot) = shared.lock() {
                            slot.push_frame(frame);
                        }
                    }
                }
            }
        });
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building preview tokio runtime")?;

    let _ = rt.block_on(async move {
        let mut was_active = false;
        let mut retry_delay = Duration::from_millis(750);
        loop {
            if !running.load(Ordering::Relaxed) {
                break;
            }
            let active_now = session_active.load(Ordering::Relaxed)
                && active_bindings.load(Ordering::Relaxed) > 0;
            if !active_now {
                was_active = false;
                retry_delay = Duration::from_millis(750);
                set_shared_status(&shared, &log_sink, monitor_id, PREVIEW_IDLE_STATUS, true);
                tokio::time::sleep(Duration::from_millis(150)).await;
                continue;
            }

            if !was_active {
                was_active = true;
                set_shared_status(
                    &shared,
                    &log_sink,
                    monitor_id,
                    "Waking relay preview...",
                    true,
                );
                tokio::time::sleep(Duration::from_millis(350)).await;
            }

            set_shared_status(
                &shared,
                &log_sink,
                monitor_id,
                "Connecting relay preview...",
                true,
            );
            let current_addr = match server_addr.lock() {
                Ok(value) => value.clone(),
                Err(_) => {
                    set_shared_status(
                        &shared,
                        &log_sink,
                        monitor_id,
                        "Preview address is unavailable.",
                        true,
                    );
                    tokio::time::sleep(Duration::from_millis(750)).await;
                    continue;
                }
            };

            let channel = match Channel::from_shared(current_addr.clone()) {
                Ok(endpoint) => match endpoint.tcp_nodelay(true).connect().await {
                    Ok(channel) => channel,
                    Err(err) => {
                        warn!(monitor_id, ?err, "launcher preview connect failed");
                        log_preview_issue(
                            &shared,
                            &log_sink,
                            monitor_id,
                            &format!("Preview host is unavailable: {err}"),
                        );
                        set_shared_status(
                            &shared,
                            &log_sink,
                            monitor_id,
                            "Preview host is unavailable.",
                            true,
                        );
                        tokio::time::sleep(retry_delay).await;
                        continue;
                    }
                },
                Err(err) => {
                    warn!(monitor_id, ?err, "launcher preview endpoint invalid");
                    log_preview_issue(
                        &shared,
                        &log_sink,
                        monitor_id,
                        &format!("Preview address is invalid: {err}"),
                    );
                    set_shared_status(
                        &shared,
                        &log_sink,
                        monitor_id,
                        "Preview address is invalid.",
                        true,
                    );
                    tokio::time::sleep(retry_delay).await;
                    continue;
                }
            };

            let mut cli = RelayClient::new(channel);
            let req = MonitorRequest {
                id: monitor_id,
                max_bitrate: profile.max_bitrate_kbit,
                requested_width: profile.requested_width.max(0) as u32,
                requested_height: profile.requested_height.max(0) as u32,
                requested_fps: profile.requested_fps,
            };
            match cli.capture_video(Request::new(req)).await {
                Ok(mut stream) => {
                    retry_delay = Duration::from_millis(750);
                    debug!(monitor_id, "launcher preview connected");
                    set_shared_status(
                        &shared,
                        &log_sink,
                        monitor_id,
                        "Waiting for stream...",
                        true,
                    );
                    loop {
                        if !session_active.load(Ordering::Relaxed)
                            || !running.load(Ordering::Relaxed)
                            || active_bindings.load(Ordering::Relaxed) == 0
                        {
                            break;
                        }
                        match tokio::time::timeout(
                            Duration::from_millis(300),
                            stream.get_mut().message(),
                        )
                        .await
                        {
                            Ok(Ok(Some(pkt))) => push_preview_packet(&appsrc, pkt),
                            Ok(Ok(None)) => {
                                set_shared_status(
                                    &shared,
                                    &log_sink,
                                    monitor_id,
                                    "Preview stream ended.",
                                    true,
                                );
                                retry_delay = Duration::from_millis(1_500);
                                break;
                            }
                            Ok(Err(err)) => {
                                warn!(monitor_id, ?err, "launcher preview stream error");
                                log_preview_issue(
                                    &shared,
                                    &log_sink,
                                    monitor_id,
                                    &format!("Preview stream error: {err}"),
                                );
                                set_shared_status(
                                    &shared,
                                    &log_sink,
                                    monitor_id,
                                    "Preview stream error. See session log.",
                                    true,
                                );
                                retry_delay =
                                    preview_retry_delay(retry_delay, Some(&err.to_string()));
                                break;
                            }
                            Err(_) => continue,
                        }
                    }
                }
                Err(err) => {
                    if preview_startup_condition(&err) {
                        debug!(
                            monitor_id,
                            ?err,
                            "launcher preview waiting for capture pipeline"
                        );
                        log_preview_issue(
                            &shared,
                            &log_sink,
                            monitor_id,
                            &format!("Waiting for capture pipeline: {err}"),
                        );
                        set_shared_status(
                            &shared,
                            &log_sink,
                            monitor_id,
                            "Waiting for capture pipeline...",
                            true,
                        );
                        retry_delay = preview_retry_delay(retry_delay, Some(err.message()));
                    } else {
                        warn!(monitor_id, ?err, "launcher preview rpc failed");
                        log_preview_issue(
                            &shared,
                            &log_sink,
                            monitor_id,
                            &format!("Preview RPC failed: {err}"),
                        );
                        set_shared_status(
                            &shared,
                            &log_sink,
                            monitor_id,
                            "Preview RPC failed. See session log.",
                            true,
                        );
                        retry_delay = preview_retry_delay(retry_delay, Some(err.message()));
                    }
                }
            }
            tokio::time::sleep(retry_delay).await;
        }
        #[allow(unreachable_code)]
        Ok::<(), anyhow::Error>(())
    });

    let _ = pipeline.set_state(gst::State::Null);

    Ok(())
}

#[cfg(not(coverage))]
fn preview_startup_condition(err: &tonic::Status) -> bool {
    let message = err.message().to_ascii_lowercase();
    err.code() == tonic::Code::Internal
        && (message.contains("starting video pipeline")
            || message.contains("failed to change its state")
            || message.contains("resource busy")
            || message.contains("device or resource busy")
            || message.contains("no signal")
            || message.contains("was not ready")
            || message.contains("no such file or directory"))
}

#[cfg(not(coverage))]
fn preview_retry_delay(current: Duration, message: Option<&str>) -> Duration {
    let current_ms = current.as_millis() as u64;
    let mut next_ms = if current_ms < 1_500 {
        1_500
    } else {
        current_ms.saturating_mul(2)
    };
    if let Some(message) = message {
        let message = message.to_ascii_lowercase();
        if message.contains("too many open files")
            || message.contains("failed to change its state")
            || message.contains("resource busy")
            || message.contains("device or resource busy")
        {
            next_ms = next_ms.max(6_000);
        }
    }
    Duration::from_millis(next_ms.min(30_000))
}

#[cfg(not(coverage))]
fn set_shared_status(
    shared: &Arc<Mutex<SharedPreviewState>>,
    log_sink: &Arc<Mutex<Option<std::sync::mpsc::Sender<String>>>>,
    monitor_id: u32,
    status: impl Into<String>,
    clear: bool,
) {
    let status = status.into();
    let should_log = if let Ok(mut slot) = shared.lock() {
        let should_log = slot.last_logged_status.as_deref() != Some(status.as_str());
        if should_log {
            slot.last_logged_status = Some(status.clone());
        }
        slot.set_status(status.clone(), clear);
        should_log
    } else {
        false
    };
    if should_log {
        log_preview_status(log_sink, monitor_id, &status);
    }
}

#[cfg(not(coverage))]
fn log_preview_issue(
    shared: &Arc<Mutex<SharedPreviewState>>,
    log_sink: &Arc<Mutex<Option<std::sync::mpsc::Sender<String>>>>,
    monitor_id: u32,
    message: &str,
) {
    let should_log = if let Ok(mut slot) = shared.lock() {
        if slot.last_logged_error.as_deref() == Some(message) {
            false
        } else {
            slot.last_logged_error = Some(message.to_string());
            true
        }
    } else {
        false
    };
    if !should_log {
        return;
    }
    if let Ok(slot) = log_sink.lock()
        && let Some(tx) = slot.as_ref()
    {
        let _ = tx.send(format!(
            "[preview:{}] {message}",
            preview_eye_label(monitor_id)
        ));
    }
}

#[cfg(not(coverage))]
fn log_preview_status(
    log_sink: &Arc<Mutex<Option<std::sync::mpsc::Sender<String>>>>,
    monitor_id: u32,
    status: &str,
) {
    if status == PREVIEW_IDLE_STATUS {
        return;
    }
    let eye = preview_eye_label(monitor_id);
    let message = match status {
        "Waking relay preview..." => format!("🪄 {eye} eye is waking the preview spell."),
        "Connecting relay preview..." => format!("🛰️ dialing the {eye} eye feed."),
        "Waiting for stream..." => {
            format!("👀 {eye} eye is connected and waiting for the first frame.")
        }
        "Preview stream ended." => format!("🌙 {eye} eye preview stream ended."),
        "Preview host is unavailable." => format!("💔 {eye} eye cannot reach the preview host."),
        "Preview address is unavailable." => {
            format!("🧭 {eye} eye does not have a usable preview address yet.")
        }
        "Preview address is invalid." => format!("🧭 {eye} eye was given a bad preview address."),
        "Waiting for capture pipeline..." => {
            format!("⏳ {eye} eye is waiting for the capture pipeline to wake up.")
        }
        "Preview stream error. See session log." => {
            format!("💥 {eye} eye hit a preview stream error. See the log spellbook for detail.")
        }
        "Preview RPC failed. See session log." => {
            format!("💥 {eye} eye preview RPC fizzled. See the log spellbook for detail.")
        }
        other => format!("🎥 {eye} eye: {other}"),
    };
    if let Ok(slot) = log_sink.lock()
        && let Some(tx) = slot.as_ref()
    {
        let _ = tx.send(format!(
            "[preview:{}] {message}",
            preview_eye_label(monitor_id)
        ));
    }
}

#[cfg(not(coverage))]
fn preview_eye_label(monitor_id: u32) -> &'static str {
    match monitor_id {
        0 => "left",
        1 => "right",
        _ => "eye",
    }
}

#[cfg(not(coverage))]
fn looks_like_preview_problem(status: &str) -> bool {
    let lower = status.to_ascii_lowercase();
    lower.contains("unavailable")
        || lower.contains("invalid")
        || lower.contains("failed")
        || lower.contains("waiting for capture pipeline")
        || lower.contains("error")
}

#[cfg(not(coverage))]
fn build_preview_pipeline(
    profile: PreviewProfile,
) -> Result<(gst::Pipeline, gst_app::AppSrc, gst_app::AppSink)> {
    let desc = format!(
        "appsrc name=src is-live=true format=time do-timestamp=true block=false ! \
         queue max-size-buffers=6 max-size-time=0 max-size-bytes=0 leaky=downstream ! \
         h264parse disable-passthrough=true ! avdec_h264 ! videoconvert ! videoscale ! \
         video/x-raw,format=RGBA,width={},height={},pixel-aspect-ratio=1/1 ! \
         appsink name=sink emit-signals=false sync=false max-buffers=1 drop=true",
        profile.display_width, profile.display_height
    );
    let pipeline = gst::parse::launch(&desc)?
        .downcast::<gst::Pipeline>()
        .expect("preview pipeline");

    let appsrc = pipeline
        .by_name("src")
        .context("missing preview appsrc")?
        .downcast::<gst_app::AppSrc>()
        .expect("preview appsrc");
    appsrc.set_caps(Some(
        &gst::Caps::builder("video/x-h264")
            .field("stream-format", &"byte-stream")
            .field("alignment", &"au")
            .build(),
    ));
    appsrc.set_format(gst::Format::Time);

    let appsink = pipeline
        .by_name("sink")
        .context("missing preview appsink")?
        .downcast::<gst_app::AppSink>()
        .expect("preview appsink");
    appsink.set_caps(Some(
        &gst::Caps::builder("video/x-raw")
            .field("format", &"RGBA")
            .field("width", &profile.display_width)
            .field("height", &profile.display_height)
            .build(),
    ));

    Ok((pipeline, appsrc, appsink))
}

#[cfg(not(coverage))]
fn push_preview_packet(appsrc: &gst_app::AppSrc, pkt: VideoPacket) {
    let mut buf = gst::Buffer::from_slice(pkt.data);
    if let Some(buf) = buf.get_mut() {
        buf.set_pts(Some(gst::ClockTime::from_useconds(pkt.pts)));
    }
    let _ = appsrc.push_buffer(buf);
}

#[cfg(not(coverage))]
fn sample_to_frame(sample: &gst::Sample) -> Option<PreviewFrame> {
    let caps = sample.caps()?;
    let structure = caps.structure(0)?;
    let width = structure.get::<i32>("width").ok()?;
    let height = structure.get::<i32>("height").ok()?;
    let buffer = sample.buffer()?;
    let map = buffer.map_readable().ok()?;
    let rgba = map.as_slice().to_vec();
    let stride = rgba.len() / height.max(1) as usize;
    Some(PreviewFrame {
        width,
        height,
        stride,
        rgba,
    })
}

#[cfg(not(coverage))]
fn preview_bitrate(var: &str, default: u32) -> u32 {
    std::env::var(var)
        .ok()
        .and_then(|raw| raw.parse::<u32>().ok())
        .unwrap_or(default)
}

#[cfg(not(coverage))]
fn preview_dimension(var: &str, default: i32) -> i32 {
    std::env::var(var)
        .ok()
        .and_then(|raw| raw.parse::<i32>().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::{
        DEFAULT_EYE_SOURCE_HEIGHT, DEFAULT_EYE_SOURCE_WIDTH, PREVIEW_HEIGHT, PREVIEW_WIDTH,
        PreviewSurface,
    };

    #[test]
    fn inline_preview_profile_uses_existing_defaults() {
        let profile = PreviewSurface::Inline.profile();
        assert_eq!(profile.display_width, PREVIEW_WIDTH);
        assert_eq!(profile.display_height, PREVIEW_HEIGHT);
        assert_eq!(profile.requested_width, DEFAULT_EYE_SOURCE_WIDTH);
        assert_eq!(profile.requested_height, DEFAULT_EYE_SOURCE_HEIGHT);
        assert_eq!(profile.requested_fps, 30);
        assert_eq!(profile.max_bitrate_kbit, 12_000);
    }

    #[test]
    fn breakout_preview_profile_defaults_to_higher_quality() {
        let profile = PreviewSurface::Window.profile();
        assert_eq!(profile.display_width, 1280);
        assert_eq!(profile.display_height, 720);
        assert_eq!(profile.requested_width, DEFAULT_EYE_SOURCE_WIDTH);
        assert_eq!(profile.requested_height, DEFAULT_EYE_SOURCE_HEIGHT);
        assert_eq!(profile.requested_fps, 30);
        assert_eq!(profile.max_bitrate_kbit, 12_000);
    }
}
