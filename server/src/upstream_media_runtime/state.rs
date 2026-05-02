use tokio::time::Instant;

#[derive(Clone, Copy, Debug)]
pub(super) struct UpstreamTimingSample {
    pub capture_pts_us: u64,
    pub send_pts_us: u64,
    pub queue_age_ms: u32,
    pub received_at: Instant,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpstreamSyncPhase {
    Acquiring,
    Syncing,
    Live,
    Healing,
    Failed,
}

impl UpstreamSyncPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Acquiring => "acquiring",
            Self::Syncing => "syncing",
            Self::Live => "live",
            Self::Healing => "healing",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct UpstreamClockState {
    pub session_id: u64,
    pub active_camera_generation: Option<u64>,
    pub active_microphone_generation: Option<u64>,
    pub session_started_at: Option<Instant>,
    pub phase: UpstreamSyncPhase,
    pub first_camera_remote_pts_us: Option<u64>,
    pub first_microphone_remote_pts_us: Option<u64>,
    pub latest_camera_remote_pts_us: Option<u64>,
    pub latest_microphone_remote_pts_us: Option<u64>,
    pub camera_startup_ready: bool,
    pub session_base_remote_pts_us: Option<u64>,
    pub last_video_local_pts_us: Option<u64>,
    pub last_audio_local_pts_us: Option<u64>,
    pub last_video_presented_pts_us: Option<u64>,
    pub last_audio_presented_pts_us: Option<u64>,
    pub camera_packet_count: u64,
    pub microphone_packet_count: u64,
    pub startup_anchor_logged: bool,
    pub playout_epoch: Option<Instant>,
    pub pairing_anchor_deadline: Option<Instant>,
    pub freshness_reanchors: u64,
    pub stale_audio_drops: u64,
    pub stale_video_drops: u64,
    pub skew_video_drops: u64,
    pub startup_timeouts: u64,
    pub video_freezes: u64,
    pub last_reason: String,
    pub latest_camera_timing: Option<UpstreamTimingSample>,
    pub latest_microphone_timing: Option<UpstreamTimingSample>,
}

impl Default for UpstreamSyncPhase {
    fn default() -> Self {
        Self::Acquiring
    }
}
