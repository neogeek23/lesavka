use anyhow::{Result, bail};
use std::collections::BTreeMap;

use crate::sync_probe::analyze::report::{SyncAnalysisReport, SyncEventPair};

use super::{PulseSegment, median};

#[path = "correlation_collapse.rs"]
mod collapse;
pub(super) use collapse::collapse_segments_by_phase;

const MARKER_WIDTH_MULTIPLIER: f64 = 1.5;
const PHASE_TOLERANCE_WIDTH_MULTIPLIER: f64 = 2.5;
const STARTUP_PHASE_ANCHOR_TOLERANCE_FRACTION: f64 = 1.0 / 3.0;
const MIN_CODED_PAIRS: usize = 3;
const DIAGNOSTIC_CODED_MAX_PAIR_GAP_S: f64 = 30.0;

#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn correlate_onsets(
    video_onsets_s: &[f64],
    audio_onsets_s: &[f64],
    pulse_period_s: f64,
    max_pair_gap_s: f64,
) -> Result<SyncAnalysisReport> {
    if video_onsets_s.is_empty() {
        bail!("video onset list is empty");
    }
    if audio_onsets_s.is_empty() {
        bail!("audio onset list is empty");
    }
    if max_pair_gap_s <= 0.0 {
        bail!("max pair gap must stay positive");
    }
    if pulse_period_s <= 0.0 {
        bail!("pulse period must stay positive");
    }

    let raw_first_video_activity_s = video_onsets_s[0];
    let raw_first_audio_activity_s = audio_onsets_s[0];
    let activity_start_delta_ms =
        (raw_first_audio_activity_s - raw_first_video_activity_s) * 1000.0;
    let (video_onsets_s, audio_onsets_s, common_window) =
        trim_onsets_to_common_activity_window(video_onsets_s, audio_onsets_s, max_pair_gap_s);
    let expected_start_skew_ms = (audio_onsets_s[0] - video_onsets_s[0]) * 1000.0;
    let video_pulses = index_onsets_by_spacing(video_onsets_s, pulse_period_s);
    let audio_pulses = index_onsets_by_spacing(audio_onsets_s, pulse_period_s);
    let offset_candidates = candidate_index_offsets(&video_pulses, &audio_pulses);
    let mut pairs = best_pairs_for_index_offsets(
        &video_pulses,
        &audio_pulses,
        &offset_candidates,
        max_pair_gap_s,
        expected_start_skew_ms,
    );

    if pairs.is_empty() && video_onsets_s.len() == 1 && audio_onsets_s.len() == 1 {
        let video_phase_s = estimate_phase(video_onsets_s, pulse_period_s);
        let audio_phase_s = estimate_phase(audio_onsets_s, pulse_period_s);
        let phase_skew_ms =
            shortest_wrapped_difference(audio_phase_s - video_phase_s, pulse_period_s) * 1000.0;
        if phase_skew_ms.abs() <= max_pair_gap_s * 1000.0 {
            pairs.push(MatchedOnsetPair::new(
                video_onsets_s[0],
                audio_onsets_s[0],
                phase_skew_ms,
                max_pair_gap_s,
            ));
        }
    }

    if pairs.is_empty() {
        bail!("no audio/video pulse pairs were close enough to compare");
    }

    Ok(sync_report_from_pairs(
        common_window.filter_onsets(video_onsets_s),
        common_window.filter_onsets(audio_onsets_s),
        false,
        activity_start_delta_ms,
        raw_first_video_activity_s,
        raw_first_audio_activity_s,
        pairs,
    ))
}

pub(crate) fn correlate_segments(
    video_segments: &[PulseSegment],
    audio_segments: &[PulseSegment],
    pulse_period_s: f64,
    pulse_width_s: f64,
    marker_tick_period: u32,
    max_pair_gap_s: f64,
) -> Result<SyncAnalysisReport> {
    if video_segments.is_empty() {
        bail!("video onset list is empty");
    }
    if audio_segments.is_empty() {
        bail!("audio onset list is empty");
    }
    if pulse_period_s <= 0.0 {
        bail!("pulse period must stay positive");
    }
    if pulse_width_s <= 0.0 {
        bail!("pulse width must stay positive");
    }
    if marker_tick_period == 0 {
        bail!("marker tick period must stay positive");
    }
    if max_pair_gap_s <= 0.0 {
        bail!("max pair gap must stay positive");
    }

    let raw_first_video_activity_s = video_segments
        .first()
        .expect("validated video segment list is not empty")
        .start_s;
    let raw_first_audio_activity_s = audio_segments
        .first()
        .expect("validated audio segment list is not empty")
        .start_s;
    let activity_start_delta_ms =
        (raw_first_audio_activity_s - raw_first_video_activity_s) * 1000.0;

    let phase_tolerance_s = segment_phase_tolerance(pulse_period_s, pulse_width_s, max_pair_gap_s);
    let video_segments =
        collapse_segments_by_phase(video_segments, pulse_period_s, phase_tolerance_s);
    let audio_segments =
        collapse_segments_by_phase(audio_segments, pulse_period_s, phase_tolerance_s);

    let video_onsets_s = video_segments
        .iter()
        .map(|segment| segment.start_s)
        .collect::<Vec<_>>();
    let audio_onsets_s = audio_segments
        .iter()
        .map(|segment| segment.start_s)
        .collect::<Vec<_>>();
    if video_onsets_s.is_empty() {
        bail!("video onset list is empty");
    }
    if audio_onsets_s.is_empty() {
        bail!("audio onset list is empty");
    }

    let (video_onsets_s, audio_onsets_s, common_window) =
        trim_onsets_to_common_activity_window(&video_onsets_s, &audio_onsets_s, max_pair_gap_s);
    let expected_start_skew_ms = (audio_onsets_s[0] - video_onsets_s[0]) * 1000.0;
    let video_marker_onsets = marker_onsets(&video_segments, pulse_width_s);
    let audio_marker_onsets = marker_onsets(&audio_segments, pulse_width_s);
    let video_marker_onsets = common_window.filter_onsets(&video_marker_onsets);
    let audio_marker_onsets = common_window.filter_onsets(&audio_marker_onsets);
    let video_indexed = index_onsets_by_spacing(video_onsets_s, pulse_period_s);
    let audio_indexed = index_onsets_by_spacing(audio_onsets_s, pulse_period_s);
    let offset_candidates = marker_index_offsets(
        &video_indexed,
        &audio_indexed,
        video_marker_onsets,
        audio_marker_onsets,
    );
    let mut pairs = best_pairs_for_index_offsets(
        &video_indexed,
        &audio_indexed,
        &offset_candidates,
        max_pair_gap_s,
        expected_start_skew_ms,
    );

    if pairs.is_empty() && video_onsets_s.len() == 1 && audio_onsets_s.len() == 1 {
        let video_phase_s = estimate_phase(video_onsets_s, pulse_period_s);
        let audio_phase_s = estimate_phase(audio_onsets_s, pulse_period_s);
        let phase_skew_ms =
            shortest_wrapped_difference(audio_phase_s - video_phase_s, pulse_period_s) * 1000.0;
        if phase_skew_ms.abs() <= max_pair_gap_s * 1000.0 {
            pairs.push(MatchedOnsetPair::new(
                video_onsets_s[0],
                audio_onsets_s[0],
                phase_skew_ms,
                max_pair_gap_s,
            ));
        }
    }

    if pairs.is_empty() {
        bail!("no audio/video pulse pairs were close enough to compare");
    }

    Ok(sync_report_from_pairs(
        video_onsets_s,
        audio_onsets_s,
        false,
        activity_start_delta_ms,
        raw_first_video_activity_s,
        raw_first_audio_activity_s,
        pairs,
    ))
}

pub(crate) fn correlate_coded_segments(
    video_segments: &[PulseSegment],
    audio_segments: &[PulseSegment],
    pulse_period_s: f64,
    pulse_width_s: f64,
    event_width_codes: &[u32],
    max_pair_gap_s: f64,
) -> Result<SyncAnalysisReport> {
    if event_width_codes.is_empty() {
        bail!("event width code sequence must not be empty");
    }
    if event_width_codes.iter().any(|code| *code == 0) {
        bail!("event width codes must stay positive");
    }
    if pulse_period_s <= 0.0 {
        bail!("pulse period must stay positive");
    }
    if pulse_width_s <= 0.0 {
        bail!("pulse width must stay positive");
    }
    if max_pair_gap_s <= 0.0 {
        bail!("max pair gap must stay positive");
    }

    let raw_first_video_activity_s = video_segments
        .first()
        .expect("validated video segment list is not empty")
        .start_s;
    let raw_first_audio_activity_s = audio_segments
        .first()
        .expect("validated audio segment list is not empty")
        .start_s;
    let activity_start_delta_ms =
        (raw_first_audio_activity_s - raw_first_video_activity_s) * 1000.0;

    let raw_video_segments = video_segments.to_vec();
    let raw_audio_segments = audio_segments.to_vec();
    let phase_tolerance_s = segment_phase_tolerance(pulse_period_s, pulse_width_s, max_pair_gap_s);
    let video_segments =
        collapse_segments_by_phase(video_segments, pulse_period_s, phase_tolerance_s);
    let audio_segments =
        collapse_segments_by_phase(audio_segments, pulse_period_s, phase_tolerance_s);
    if video_segments.is_empty() {
        bail!("video onset list is empty");
    }
    if audio_segments.is_empty() {
        bail!("audio onset list is empty");
    }

    let video_onsets_s = video_segments
        .iter()
        .map(|segment| segment.start_s)
        .collect::<Vec<_>>();
    let audio_onsets_s = audio_segments
        .iter()
        .map(|segment| segment.start_s)
        .collect::<Vec<_>>();
    let (_, _, common_window) =
        trim_onsets_to_common_activity_window(&video_onsets_s, &audio_onsets_s, max_pair_gap_s);
    let filtered_video_segments = filter_segments_to_window(&video_segments, common_window);
    let filtered_audio_segments = filter_segments_to_window(&audio_segments, common_window);
    if filtered_video_segments.is_empty() || filtered_audio_segments.is_empty() {
        return correlate_segments(
            &video_segments,
            &audio_segments,
            pulse_period_s,
            pulse_width_s,
            1,
            max_pair_gap_s,
        );
    }

    let expected_start_skew_ms =
        (filtered_audio_segments[0].start_s - filtered_video_segments[0].start_s) * 1000.0;
    let video_indexed = index_coded_segments_by_spacing(
        &filtered_video_segments,
        pulse_period_s,
        pulse_width_s,
        event_width_codes,
    );
    let audio_indexed = index_coded_segments_by_spacing(
        &filtered_audio_segments,
        pulse_period_s,
        pulse_width_s,
        event_width_codes,
    );
    let offset_candidates = candidate_coded_index_offsets(&video_indexed, &audio_indexed);
    let pairs = best_coded_pairs_for_index_offsets(
        &video_indexed,
        &audio_indexed,
        &offset_candidates,
        event_width_codes,
        max_pair_gap_s,
        expected_start_skew_ms,
    );

    if pairs.len() < MIN_CODED_PAIRS {
        let time_pairs = best_coded_pairs_by_time(
            &filtered_video_segments,
            &filtered_audio_segments,
            pulse_width_s,
            event_width_codes,
            max_pair_gap_s,
        );
        if time_pairs.len() >= MIN_CODED_PAIRS {
            let video_onsets_s = filtered_video_segments
                .iter()
                .map(|segment| segment.start_s)
                .collect::<Vec<_>>();
            let audio_onsets_s = filtered_audio_segments
                .iter()
                .map(|segment| segment.start_s)
                .collect::<Vec<_>>();
            return Ok(sync_report_from_pairs(
                &video_onsets_s,
                &audio_onsets_s,
                true,
                activity_start_delta_ms,
                raw_first_video_activity_s,
                raw_first_audio_activity_s,
                time_pairs,
            ));
        }

        if let Some((raw_filtered_video_segments, raw_filtered_audio_segments, raw_pairs)) =
            best_coded_pairs_for_raw_segments(
                &raw_video_segments,
                &raw_audio_segments,
                pulse_period_s,
                pulse_width_s,
                event_width_codes,
                max_pair_gap_s,
            )
            && raw_pairs.len() >= MIN_CODED_PAIRS
        {
            let video_onsets_s = raw_filtered_video_segments
                .iter()
                .map(|segment| segment.start_s)
                .collect::<Vec<_>>();
            let audio_onsets_s = raw_filtered_audio_segments
                .iter()
                .map(|segment| segment.start_s)
                .collect::<Vec<_>>();
            return Ok(sync_report_from_pairs(
                &video_onsets_s,
                &audio_onsets_s,
                true,
                activity_start_delta_ms,
                raw_first_video_activity_s,
                raw_first_audio_activity_s,
                raw_pairs,
            ));
        }

        let raw_full_video_indexed = index_coded_segments_by_spacing(
            &raw_video_segments,
            pulse_period_s,
            pulse_width_s,
            event_width_codes,
        );
        let raw_full_audio_indexed = index_coded_segments_by_spacing(
            &raw_audio_segments,
            pulse_period_s,
            pulse_width_s,
            event_width_codes,
        );
        let diagnostic_pairs = diagnostic_coded_pairs_for_index_offsets(
            &raw_full_video_indexed,
            &raw_full_audio_indexed,
            &candidate_coded_index_offsets(&raw_full_video_indexed, &raw_full_audio_indexed),
            event_width_codes,
            DIAGNOSTIC_CODED_MAX_PAIR_GAP_S,
            activity_start_delta_ms,
        );
        if diagnostic_pairs.len() >= MIN_CODED_PAIRS {
            let raw_full_video_onsets_s = raw_video_segments
                .iter()
                .map(|segment| segment.start_s)
                .collect::<Vec<_>>();
            let raw_full_audio_onsets_s = raw_audio_segments
                .iter()
                .map(|segment| segment.start_s)
                .collect::<Vec<_>>();
            return Ok(sync_report_from_pairs(
                &raw_full_video_onsets_s,
                &raw_full_audio_onsets_s,
                true,
                activity_start_delta_ms,
                raw_first_video_activity_s,
                raw_first_audio_activity_s,
                diagnostic_pairs,
            ));
        }

        if activity_start_delta_ms.abs() >= 1_000.0 {
            return correlate_segments(
                &video_segments,
                &audio_segments,
                pulse_period_s,
                pulse_width_s,
                1,
                max_pair_gap_s,
            );
        }
        bail!(
            "need at least {MIN_CODED_PAIRS} matching coded pulse pairs; saw {}; raw activity delta was {activity_start_delta_ms:+.1} ms (video={raw_first_video_activity_s:.3}s audio={raw_first_audio_activity_s:.3}s)",
            pairs.len()
        );
    }

    let video_onsets_s = filtered_video_segments
        .iter()
        .map(|segment| segment.start_s)
        .collect::<Vec<_>>();
    let audio_onsets_s = filtered_audio_segments
        .iter()
        .map(|segment| segment.start_s)
        .collect::<Vec<_>>();
    Ok(sync_report_from_pairs(
        &video_onsets_s,
        &audio_onsets_s,
        true,
        activity_start_delta_ms,
        raw_first_video_activity_s,
        raw_first_audio_activity_s,
        pairs,
    ))
}

fn best_coded_pairs_for_raw_segments(
    video_segments: &[PulseSegment],
    audio_segments: &[PulseSegment],
    pulse_period_s: f64,
    pulse_width_s: f64,
    event_width_codes: &[u32],
    max_pair_gap_s: f64,
) -> Option<(Vec<PulseSegment>, Vec<PulseSegment>, Vec<MatchedOnsetPair>)> {
    if video_segments.is_empty() || audio_segments.is_empty() {
        return None;
    }

    let video_onsets_s = video_segments
        .iter()
        .map(|segment| segment.start_s)
        .collect::<Vec<_>>();
    let audio_onsets_s = audio_segments
        .iter()
        .map(|segment| segment.start_s)
        .collect::<Vec<_>>();
    let (_, _, common_window) =
        trim_onsets_to_common_activity_window(&video_onsets_s, &audio_onsets_s, max_pair_gap_s);
    let filtered_video_segments = filter_segments_to_window(video_segments, common_window);
    let filtered_audio_segments = filter_segments_to_window(audio_segments, common_window);
    if filtered_video_segments.is_empty() || filtered_audio_segments.is_empty() {
        return None;
    }

    let expected_start_skew_ms =
        (filtered_audio_segments[0].start_s - filtered_video_segments[0].start_s) * 1000.0;
    let video_indexed = index_coded_segments_by_spacing(
        &filtered_video_segments,
        pulse_period_s,
        pulse_width_s,
        event_width_codes,
    );
    let audio_indexed = index_coded_segments_by_spacing(
        &filtered_audio_segments,
        pulse_period_s,
        pulse_width_s,
        event_width_codes,
    );
    let index_pairs = best_coded_pairs_for_index_offsets(
        &video_indexed,
        &audio_indexed,
        &candidate_coded_index_offsets(&video_indexed, &audio_indexed),
        event_width_codes,
        max_pair_gap_s,
        expected_start_skew_ms,
    );
    let time_pairs = best_coded_pairs_by_time(
        &filtered_video_segments,
        &filtered_audio_segments,
        pulse_width_s,
        event_width_codes,
        max_pair_gap_s,
    );
    let pairs = if time_pairs.len() > index_pairs.len() {
        time_pairs
    } else {
        index_pairs
    };

    Some((filtered_video_segments, filtered_audio_segments, pairs))
}

#[derive(Clone, Copy)]
struct CommonActivityWindow {
    start_s: f64,
    end_s: f64,
}

impl CommonActivityWindow {
    fn filter_onsets(self, onsets_s: &[f64]) -> &[f64] {
        let start = onsets_s.partition_point(|onset_s| *onset_s < self.start_s);
        let end = onsets_s.partition_point(|onset_s| *onset_s <= self.end_s);
        &onsets_s[start..end]
    }
}

fn trim_onsets_to_common_activity_window<'a>(
    video_onsets_s: &'a [f64],
    audio_onsets_s: &'a [f64],
    max_pair_gap_s: f64,
) -> (&'a [f64], &'a [f64], CommonActivityWindow) {
    let common_window = CommonActivityWindow {
        start_s: (video_onsets_s
            .first()
            .copied()
            .expect("validated video onset list is not empty")
            .max(
                audio_onsets_s
                    .first()
                    .copied()
                    .expect("validated audio onset list is not empty"),
            )
            - max_pair_gap_s)
            .max(0.0),
        end_s: video_onsets_s
            .last()
            .copied()
            .expect("validated video onset list is not empty")
            .min(
                audio_onsets_s
                    .last()
                    .copied()
                    .expect("validated audio onset list is not empty"),
            )
            + max_pair_gap_s,
    };
    let trimmed_video_onsets_s = common_window.filter_onsets(video_onsets_s);
    let trimmed_audio_onsets_s = common_window.filter_onsets(audio_onsets_s);
    if trimmed_video_onsets_s.is_empty() || trimmed_audio_onsets_s.is_empty() {
        return (video_onsets_s, audio_onsets_s, common_window);
    }

    (
        trimmed_video_onsets_s,
        trimmed_audio_onsets_s,
        common_window,
    )
}

fn filter_segments_to_window(
    segments: &[PulseSegment],
    common_window: CommonActivityWindow,
) -> Vec<PulseSegment> {
    segments
        .iter()
        .copied()
        .filter(|segment| {
            segment.start_s >= common_window.start_s && segment.start_s <= common_window.end_s
        })
        .collect()
}

fn segment_phase_tolerance(pulse_period_s: f64, pulse_width_s: f64, max_pair_gap_s: f64) -> f64 {
    (pulse_width_s * PHASE_TOLERANCE_WIDTH_MULTIPLIER)
        .max(max_pair_gap_s.min(pulse_period_s / 3.0))
        .min(pulse_period_s / 2.5)
}

pub(super) fn estimate_phase(onsets_s: &[f64], pulse_period_s: f64) -> f64 {
    let (sum_sin, sum_cos) =
        onsets_s
            .iter()
            .copied()
            .fold((0.0_f64, 0.0_f64), |(sum_sin, sum_cos), onset| {
                let wrapped = onset.rem_euclid(pulse_period_s);
                let angle = (wrapped / pulse_period_s) * std::f64::consts::TAU;
                (sum_sin + angle.sin(), sum_cos + angle.cos())
            });

    let mean_angle = sum_sin.atan2(sum_cos).rem_euclid(std::f64::consts::TAU);
    (mean_angle / std::f64::consts::TAU) * pulse_period_s
}

pub(super) fn index_onsets_by_spacing(onsets_s: &[f64], pulse_period_s: f64) -> BTreeMap<i64, f64> {
    let mut indexed = BTreeMap::new();
    let Some(first_onset) = onsets_s.first().copied() else {
        return indexed;
    };

    let mut pulse_index = 0_i64;
    let mut previous_onset = first_onset;
    indexed.insert(pulse_index, first_onset);
    for onset in onsets_s.iter().copied().skip(1) {
        let pulse_steps = ((onset - previous_onset) / pulse_period_s).round().max(1.0) as i64;
        pulse_index += pulse_steps;
        indexed.insert(pulse_index, onset);
        previous_onset = onset;
    }
    indexed
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CodedPulseSegment {
    start_s: f64,
    code: u32,
}

fn index_coded_segments_by_spacing(
    segments: &[PulseSegment],
    pulse_period_s: f64,
    pulse_width_s: f64,
    event_width_codes: &[u32],
) -> BTreeMap<i64, CodedPulseSegment> {
    let mut indexed = BTreeMap::new();
    let Some(first_segment) = segments.first().copied() else {
        return indexed;
    };

    let mut pulse_index = 0_i64;
    let mut previous_start = first_segment.start_s;
    indexed.insert(
        pulse_index,
        CodedPulseSegment {
            start_s: first_segment.start_s,
            code: nearest_event_width_code(
                first_segment.duration_s,
                pulse_width_s,
                event_width_codes,
            ),
        },
    );
    for segment in segments.iter().copied().skip(1) {
        let pulse_steps = ((segment.start_s - previous_start) / pulse_period_s)
            .round()
            .max(1.0) as i64;
        pulse_index += pulse_steps;
        indexed.insert(
            pulse_index,
            CodedPulseSegment {
                start_s: segment.start_s,
                code: nearest_event_width_code(
                    segment.duration_s,
                    pulse_width_s,
                    event_width_codes,
                ),
            },
        );
        previous_start = segment.start_s;
    }
    indexed
}

fn nearest_event_width_code(duration_s: f64, pulse_width_s: f64, event_width_codes: &[u32]) -> u32 {
    let ratio = duration_s / pulse_width_s.max(f64::EPSILON);
    event_width_codes
        .iter()
        .copied()
        .min_by(|left, right| {
            let left_error = (ratio - f64::from(*left)).abs();
            let right_error = (ratio - f64::from(*right)).abs();
            left_error.total_cmp(&right_error)
        })
        .unwrap_or(1)
}

pub(super) fn candidate_index_offsets(
    video_indexed: &BTreeMap<i64, f64>,
    audio_indexed: &BTreeMap<i64, f64>,
) -> Vec<i64> {
    if video_indexed.is_empty() || audio_indexed.is_empty() {
        return Vec::new();
    }

    let video_min = *video_indexed
        .keys()
        .next()
        .expect("non-empty indexed video onset map has a first key");
    let video_max = *video_indexed
        .keys()
        .next_back()
        .expect("non-empty indexed video onset map has a last key");
    let audio_min = *audio_indexed
        .keys()
        .next()
        .expect("non-empty indexed audio onset map has a first key");
    let audio_max = *audio_indexed
        .keys()
        .next_back()
        .expect("non-empty indexed audio onset map has a last key");

    (audio_min - video_max..=audio_max - video_min).collect()
}

fn candidate_coded_index_offsets(
    video_indexed: &BTreeMap<i64, CodedPulseSegment>,
    audio_indexed: &BTreeMap<i64, CodedPulseSegment>,
) -> Vec<i64> {
    if video_indexed.is_empty() || audio_indexed.is_empty() {
        return Vec::new();
    }

    let video_min = *video_indexed
        .keys()
        .next()
        .expect("non-empty indexed video map has a first key");
    let video_max = *video_indexed
        .keys()
        .next_back()
        .expect("non-empty indexed video map has a last key");
    let audio_min = *audio_indexed
        .keys()
        .next()
        .expect("non-empty indexed audio map has a first key");
    let audio_max = *audio_indexed
        .keys()
        .next_back()
        .expect("non-empty indexed audio map has a last key");

    (audio_min - video_max..=audio_max - video_min).collect()
}

pub(super) fn marker_index_offsets(
    video_indexed: &BTreeMap<i64, f64>,
    audio_indexed: &BTreeMap<i64, f64>,
    video_marker_onsets: &[f64],
    audio_marker_onsets: &[f64],
) -> Vec<i64> {
    let mut offsets = Vec::new();
    if !video_marker_onsets.is_empty() && !audio_marker_onsets.is_empty() {
        let video_markers = pulse_indices_for_onsets(video_indexed, video_marker_onsets);
        let audio_markers = pulse_indices_for_onsets(audio_indexed, audio_marker_onsets);
        for video_marker in &video_markers {
            for audio_marker in &audio_markers {
                offsets.push(audio_marker - video_marker);
            }
        }
    }

    offsets.extend(candidate_index_offsets(video_indexed, audio_indexed));
    offsets.sort_unstable();
    offsets.dedup();
    offsets
}

fn pulse_indices_for_onsets(indexed: &BTreeMap<i64, f64>, marker_onsets: &[f64]) -> Vec<i64> {
    marker_onsets
        .iter()
        .filter_map(|marker_onset| {
            indexed.iter().find_map(|(pulse_index, onset)| {
                ((onset - marker_onset).abs() < 0.000_001).then_some(*pulse_index)
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
struct MatchedOnsetPair {
    video_time_s: f64,
    audio_time_s: f64,
    skew_ms: f64,
    confidence: f64,
    server_event_id: Option<usize>,
    event_code: Option<u32>,
}

impl MatchedOnsetPair {
    fn new(video_time_s: f64, audio_time_s: f64, skew_ms: f64, max_pair_gap_s: f64) -> Self {
        let max_pair_gap_ms = max_pair_gap_s * 1000.0;
        let confidence = if max_pair_gap_ms <= 0.0 {
            0.0
        } else {
            (1.0 - (skew_ms.abs() / max_pair_gap_ms)).clamp(0.0, 1.0)
        };
        Self {
            video_time_s,
            audio_time_s,
            skew_ms,
            confidence,
            server_event_id: None,
            event_code: None,
        }
    }

    fn with_identity(mut self, event_width_codes: &[u32], event_code: u32) -> Self {
        self.server_event_id = unique_event_id_for_code(event_width_codes, event_code);
        self.event_code = Some(event_code);
        self
    }
}

fn best_pairs_for_index_offsets(
    video_indexed: &BTreeMap<i64, f64>,
    audio_indexed: &BTreeMap<i64, f64>,
    offset_candidates: &[i64],
    max_pair_gap_s: f64,
    expected_start_skew_ms: f64,
) -> Vec<MatchedOnsetPair> {
    let max_pair_gap_ms = max_pair_gap_s * 1000.0;
    let startup_phase_anchor_tolerance_ms =
        max_pair_gap_ms * STARTUP_PHASE_ANCHOR_TOLERANCE_FRACTION;
    let mut best: Option<(bool, usize, f64, f64, Vec<MatchedOnsetPair>)> = None;

    for offset in offset_candidates.iter().copied() {
        let pairs = video_indexed
            .iter()
            .filter_map(|(pulse_index, video_time)| {
                audio_indexed
                    .get(&(pulse_index + offset))
                    .map(|audio_time| {
                        let skew_ms = (audio_time - video_time) * 1000.0;
                        MatchedOnsetPair::new(*video_time, *audio_time, skew_ms, max_pair_gap_s)
                    })
            })
            .filter(|pair| pair.skew_ms.abs() <= max_pair_gap_ms)
            .collect::<Vec<_>>();
        if pairs.is_empty() {
            continue;
        }

        let mean_abs_skew_ms =
            pairs.iter().map(|pair| pair.skew_ms.abs()).sum::<f64>() / pairs.len() as f64;
        let startup_phase_anchor_error_ms = (pairs[0].skew_ms - expected_start_skew_ms).abs();
        let startup_phase_anchor_consistent =
            startup_phase_anchor_error_ms <= startup_phase_anchor_tolerance_ms;
        match &best {
            Some((
                best_anchor_consistent,
                best_count,
                best_anchor_error_ms,
                best_mean_abs_skew_ms,
                _,
            )) if (!startup_phase_anchor_consistent && *best_anchor_consistent)
                || (startup_phase_anchor_consistent == *best_anchor_consistent
                    && (pairs.len() < *best_count
                        || (pairs.len() == *best_count
                            && (startup_phase_anchor_error_ms > *best_anchor_error_ms
                                || (startup_phase_anchor_error_ms == *best_anchor_error_ms
                                    && mean_abs_skew_ms >= *best_mean_abs_skew_ms))))) => {}
            _ => {
                best = Some((
                    startup_phase_anchor_consistent,
                    pairs.len(),
                    startup_phase_anchor_error_ms,
                    mean_abs_skew_ms,
                    pairs,
                ))
            }
        }
    }

    best.map(|(_, _, _, _, pairs)| pairs).unwrap_or_default()
}

fn best_coded_pairs_for_index_offsets(
    video_indexed: &BTreeMap<i64, CodedPulseSegment>,
    audio_indexed: &BTreeMap<i64, CodedPulseSegment>,
    offset_candidates: &[i64],
    event_width_codes: &[u32],
    max_pair_gap_s: f64,
    expected_start_skew_ms: f64,
) -> Vec<MatchedOnsetPair> {
    let max_pair_gap_ms = max_pair_gap_s * 1000.0;
    let startup_phase_anchor_tolerance_ms =
        max_pair_gap_ms * STARTUP_PHASE_ANCHOR_TOLERANCE_FRACTION;
    let mut best: Option<(bool, usize, f64, f64, Vec<MatchedOnsetPair>)> = None;

    for offset in offset_candidates.iter().copied() {
        let pairs = video_indexed
            .iter()
            .filter_map(|(pulse_index, video)| {
                audio_indexed
                    .get(&(pulse_index + offset))
                    .filter(|audio| audio.code == video.code)
                    .map(|audio| {
                        let skew_ms = (audio.start_s - video.start_s) * 1000.0;
                        MatchedOnsetPair::new(video.start_s, audio.start_s, skew_ms, max_pair_gap_s)
                            .with_identity(event_width_codes, video.code)
                    })
            })
            .filter(|pair| pair.skew_ms.abs() <= max_pair_gap_ms)
            .collect::<Vec<_>>();
        if pairs.is_empty() {
            continue;
        }

        let mean_abs_skew_ms =
            pairs.iter().map(|pair| pair.skew_ms.abs()).sum::<f64>() / pairs.len() as f64;
        let startup_phase_anchor_error_ms = (pairs[0].skew_ms - expected_start_skew_ms).abs();
        let startup_phase_anchor_consistent =
            startup_phase_anchor_error_ms <= startup_phase_anchor_tolerance_ms;
        match &best {
            Some((
                best_anchor_consistent,
                best_count,
                best_anchor_error_ms,
                best_mean_abs_skew_ms,
                _,
            )) if (!startup_phase_anchor_consistent && *best_anchor_consistent)
                || (startup_phase_anchor_consistent == *best_anchor_consistent
                    && (pairs.len() < *best_count
                        || (pairs.len() == *best_count
                            && (startup_phase_anchor_error_ms > *best_anchor_error_ms
                                || (startup_phase_anchor_error_ms == *best_anchor_error_ms
                                    && mean_abs_skew_ms >= *best_mean_abs_skew_ms))))) => {}
            _ => {
                best = Some((
                    startup_phase_anchor_consistent,
                    pairs.len(),
                    startup_phase_anchor_error_ms,
                    mean_abs_skew_ms,
                    pairs,
                ))
            }
        }
    }

    best.map(|(_, _, _, _, pairs)| pairs).unwrap_or_default()
}

fn best_coded_pairs_by_time(
    video_segments: &[PulseSegment],
    audio_segments: &[PulseSegment],
    pulse_width_s: f64,
    event_width_codes: &[u32],
    max_pair_gap_s: f64,
) -> Vec<MatchedOnsetPair> {
    let max_pair_gap_ms = max_pair_gap_s * 1000.0;
    let mut used_audio = vec![false; audio_segments.len()];
    let mut pairs = Vec::new();

    for video in video_segments {
        let video_code =
            nearest_event_width_code(video.duration_s, pulse_width_s, event_width_codes);
        let best_audio = audio_segments
            .iter()
            .enumerate()
            .filter(|(index, audio)| {
                !used_audio[*index]
                    && nearest_event_width_code(audio.duration_s, pulse_width_s, event_width_codes)
                        == video_code
            })
            .map(|(index, audio)| {
                let skew_ms = (audio.start_s - video.start_s) * 1000.0;
                (index, audio, skew_ms)
            })
            .filter(|(_, _, skew_ms)| skew_ms.abs() <= max_pair_gap_ms)
            .min_by(|(_, _, left_skew), (_, _, right_skew)| {
                left_skew.abs().total_cmp(&right_skew.abs())
            });

        if let Some((audio_index, audio, skew_ms)) = best_audio {
            used_audio[audio_index] = true;
            pairs.push(
                MatchedOnsetPair::new(video.start_s, audio.start_s, skew_ms, max_pair_gap_s)
                    .with_identity(event_width_codes, video_code),
            );
        }
    }

    pairs
}

fn diagnostic_coded_pairs_for_index_offsets(
    video_indexed: &BTreeMap<i64, CodedPulseSegment>,
    audio_indexed: &BTreeMap<i64, CodedPulseSegment>,
    offset_candidates: &[i64],
    event_width_codes: &[u32],
    max_pair_gap_s: f64,
    expected_start_skew_ms: f64,
) -> Vec<MatchedOnsetPair> {
    let max_pair_gap_ms = max_pair_gap_s * 1000.0;
    let mut best: Option<(f64, usize, f64, Vec<MatchedOnsetPair>)> = None;

    for offset in offset_candidates.iter().copied() {
        let pairs = video_indexed
            .iter()
            .filter_map(|(pulse_index, video)| {
                audio_indexed
                    .get(&(pulse_index + offset))
                    .filter(|audio| audio.code == video.code)
                    .map(|audio| {
                        let skew_ms = (audio.start_s - video.start_s) * 1000.0;
                        MatchedOnsetPair::new(video.start_s, audio.start_s, skew_ms, max_pair_gap_s)
                            .with_identity(event_width_codes, video.code)
                    })
            })
            .filter(|pair| pair.skew_ms.abs() <= max_pair_gap_ms)
            .collect::<Vec<_>>();
        if pairs.is_empty() {
            continue;
        }

        let anchor_error_ms = (pairs[0].skew_ms - expected_start_skew_ms).abs();
        let mean_abs_skew_ms =
            pairs.iter().map(|pair| pair.skew_ms.abs()).sum::<f64>() / pairs.len() as f64;
        match &best {
            Some((best_anchor_error_ms, best_count, best_mean_abs_skew_ms, _))
                if anchor_error_ms > *best_anchor_error_ms
                    || (anchor_error_ms == *best_anchor_error_ms
                        && (pairs.len() < *best_count
                            || (pairs.len() == *best_count
                                && mean_abs_skew_ms >= *best_mean_abs_skew_ms))) => {}
            _ => best = Some((anchor_error_ms, pairs.len(), mean_abs_skew_ms, pairs)),
        }
    }

    best.map(|(_, _, _, pairs)| pairs).unwrap_or_default()
}

pub(super) fn marker_onsets(segments: &[PulseSegment], pulse_width_s: f64) -> Vec<f64> {
    let threshold = pulse_width_s * MARKER_WIDTH_MULTIPLIER;
    segments
        .iter()
        .filter(|segment| segment.duration_s >= threshold)
        .map(|segment| segment.start_s)
        .collect()
}

pub(super) fn shortest_wrapped_difference(delta_s: f64, pulse_period_s: f64) -> f64 {
    let half_period = pulse_period_s / 2.0;
    ((delta_s + half_period).rem_euclid(pulse_period_s)) - half_period
}

fn sync_report_from_pairs(
    video_onsets_s: &[f64],
    audio_onsets_s: &[f64],
    coded_events: bool,
    activity_start_delta_ms: f64,
    raw_first_video_activity_s: f64,
    raw_first_audio_activity_s: f64,
    pairs: Vec<MatchedOnsetPair>,
) -> SyncAnalysisReport {
    let paired_events = pairs
        .iter()
        .enumerate()
        .map(|(event_id, pair)| SyncEventPair {
            event_id: pair.server_event_id.unwrap_or(event_id),
            server_event_id: pair.server_event_id,
            event_code: pair.event_code,
            video_time_s: pair.video_time_s,
            audio_time_s: pair.audio_time_s,
            skew_ms: pair.skew_ms,
            confidence: pair.confidence,
        })
        .collect::<Vec<_>>();
    let skews_ms = paired_events
        .iter()
        .map(|event| event.skew_ms)
        .collect::<Vec<_>>();
    let mut sorted_skews = skews_ms.clone();
    sorted_skews.sort_by(|left, right| left.total_cmp(right));
    let first_skew_ms = *skews_ms.first().expect("paired skew list is not empty");
    let last_skew_ms = *skews_ms.last().expect("paired skew list is not empty");
    let mean_skew_ms = skews_ms.iter().sum::<f64>() / skews_ms.len() as f64;
    let median_skew_ms = median(sorted_skews);
    let max_abs_skew_ms = skews_ms
        .iter()
        .copied()
        .map(f64::abs)
        .fold(0.0_f64, f64::max);

    SyncAnalysisReport {
        video_event_count: video_onsets_s.len(),
        audio_event_count: audio_onsets_s.len(),
        paired_event_count: skews_ms.len(),
        coded_events,
        activity_start_delta_ms,
        raw_first_video_activity_s,
        raw_first_audio_activity_s,
        first_skew_ms,
        last_skew_ms,
        mean_skew_ms,
        median_skew_ms,
        max_abs_skew_ms,
        drift_ms: last_skew_ms - first_skew_ms,
        skews_ms,
        video_onsets_s: video_onsets_s.to_vec(),
        audio_onsets_s: audio_onsets_s.to_vec(),
        paired_events,
    }
}

fn unique_event_id_for_code(event_width_codes: &[u32], event_code: u32) -> Option<usize> {
    let mut matches = event_width_codes
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, code)| *code == event_code);
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}
