use anyhow::{Result, bail};

mod correlation;
#[cfg(test)]
mod tests;

pub(crate) use correlation::{correlate_coded_segments, correlate_segments};

pub(super) const DEFAULT_AUDIO_SAMPLE_RATE_HZ: u32 = 48_000;
// Real HDMI/capture paths can preserve pulse shape while compressing its absolute
// luma swing into a narrower band, so keep this guard modest and let the
// segment logic reject genuinely flat/noisy traces.
const MIN_VIDEO_CONTRAST: u8 = 4;
const MAX_VIDEO_ACTIVE_FRAME_FRACTION: f64 = 0.35;
const MAX_VIDEO_FLICKER_SEGMENT_FRAME_MULTIPLIER: f64 = 1.5;
const MIN_COLOR_PULSE_SATURATION: u8 = 36;
const MIN_COLOR_PULSE_VALUE: u8 = 70;
const MAX_COLOR_DISTANCE_SQUARED: u32 = 24_000;
const DOMINANT_COLOR_MARGIN: i16 = 28;
const MAX_COLOR_OBSERVED_DURATION_MULTIPLIER: f64 = 1.55;
const MAX_COLOR_OBSERVED_DURATION_SLACK_S: f64 = 0.08;
const MAX_AUDIO_PULSE_INTERNAL_GAP_S: f64 = 0.16;
const MIN_AUDIO_PROBE_PEAK: f64 = 25.0;
const AUDIO_ENVELOPE_THRESHOLD_FRACTION: f64 = 0.30;
const AUDIO_SAMPLE_THRESHOLD_FRACTION: f64 = 0.22;
const AUDIO_TONE_FREQUENCIES_HZ: [f64; 16] = [
    620.0, 780.0, 940.0, 1120.0, 1320.0, 1540.0, 1780.0, 2040.0, 2320.0, 2620.0, 2960.0, 3340.0,
    3760.0, 4220.0, 4740.0, 5320.0,
];
const MIN_TONE_ENVELOPE_PEAK: f64 = 18.0;
const MIN_TONE_CONTRAST_FRACTION_OF_AMPLITUDE: f64 = 0.12;
const MIN_TONE_CODE_DOMINANCE_RATIO: f64 = 1.35;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct VideoColorFrame {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PulseSegment {
    pub start_s: f64,
    pub end_s: f64,
    pub duration_s: f64,
}

pub fn detect_video_onsets(timestamps_s: &[f64], brightness: &[u8]) -> Result<Vec<f64>> {
    Ok(detect_video_segments(timestamps_s, brightness)?
        .into_iter()
        .map(|segment| segment.start_s)
        .collect())
}

pub(crate) fn detect_video_segments(
    timestamps_s: &[f64],
    brightness: &[u8],
) -> Result<Vec<PulseSegment>> {
    let frame_count = timestamps_s.len().min(brightness.len());
    if frame_count == 0 {
        bail!("capture did not contain any video frames");
    }

    let slice = &brightness[..frame_count];
    let min = *slice.iter().min().expect("non-empty brightness slice");
    let max = *slice.iter().max().expect("non-empty brightness slice");
    if max.saturating_sub(min) < MIN_VIDEO_CONTRAST {
        bail!("video flash contrast is too low to detect sync pulses");
    }
    let threshold = ((u16::from(min) + u16::from(max)) / 2) as u8;
    let frame_step_s = median_frame_step_seconds(&timestamps_s[..frame_count]).max(1.0 / 120.0);
    let active_frames = slice
        .iter()
        .copied()
        .filter(|level| *level >= threshold)
        .count();
    let mut segments = Vec::new();
    let mut previous_active = false;
    let mut segment_start = 0.0_f64;
    let mut previous_timestamp = None;
    let mut last_active_timestamp = None;
    for (timestamp, level) in timestamps_s.iter().copied().zip(slice.iter().copied()) {
        let active = level >= threshold;
        if active && !previous_active {
            segment_start = previous_timestamp
                .map(|prior| edge_midpoint(prior, timestamp))
                .unwrap_or(timestamp);
        }
        if active {
            last_active_timestamp = Some(timestamp);
        }
        if previous_active && !active {
            let end_s = edge_midpoint(
                last_active_timestamp.unwrap_or(timestamp - frame_step_s),
                timestamp,
            )
            .max(segment_start + frame_step_s / 2.0);
            segments.push(PulseSegment {
                start_s: segment_start,
                end_s,
                duration_s: end_s - segment_start,
            });
        }
        previous_active = active;
        previous_timestamp = Some(timestamp);
    }
    if previous_active {
        let last_timestamp = timestamps_s[frame_count - 1];
        let end_s = last_timestamp + frame_step_s / 2.0;
        segments.push(PulseSegment {
            start_s: segment_start,
            end_s,
            duration_s: end_s - segment_start,
        });
    }

    let active_fraction = active_frames as f64 / frame_count as f64;
    let median_segment_duration_s =
        median(segments.iter().map(|segment| segment.duration_s).collect());
    if active_fraction > MAX_VIDEO_ACTIVE_FRAME_FRACTION
        && median_segment_duration_s <= frame_step_s * MAX_VIDEO_FLICKER_SEGMENT_FRAME_MULTIPLIER
    {
        bail!("video flash trace looks like frame-to-frame flicker, not sync pulses");
    }

    Ok(segments)
}

pub(crate) fn detect_color_coded_video_segments(
    timestamps_s: &[f64],
    frames: &[VideoColorFrame],
    event_codes: &[u32],
    pulse_width_s: f64,
) -> Result<Vec<PulseSegment>> {
    let frame_count = timestamps_s.len().min(frames.len());
    if frame_count == 0 {
        bail!("capture did not contain any video frames");
    }
    if pulse_width_s <= 0.0 {
        bail!("pulse width must stay positive");
    }
    if event_codes.is_empty() {
        bail!("event code list must not be empty");
    }
    if let Some(unsupported) = event_codes
        .iter()
        .find(|code| color_for_event_code(**code).is_none())
    {
        bail!("event code {unsupported} has no video color signature");
    }

    let frame_step_s = median_frame_step_seconds(&timestamps_s[..frame_count]).max(1.0 / 120.0);
    let mut segments = Vec::new();
    let mut previous_code = None::<u32>;
    let mut segment_start = 0.0_f64;
    let mut previous_timestamp = None;
    let mut last_active_timestamp = None;
    let mut segment_codes = Vec::<u32>::new();

    for (timestamp, frame) in timestamps_s.iter().copied().zip(frames.iter().copied()) {
        let code = color_event_code_for_codes(frame, event_codes);
        if code.is_some() && previous_code.is_none() {
            segment_start = previous_timestamp
                .map(|prior| edge_midpoint(prior, timestamp))
                .unwrap_or(timestamp);
            segment_codes.clear();
        }
        if let Some(code) = code {
            last_active_timestamp = Some(timestamp);
            segment_codes.push(code);
        }
        if previous_code.is_some() && code.is_none() {
            push_color_segment(
                &mut segments,
                segment_start,
                edge_midpoint(
                    last_active_timestamp.unwrap_or(timestamp - frame_step_s),
                    timestamp,
                ),
                pulse_width_s,
                &segment_codes,
                frame_step_s,
            );
            segment_codes.clear();
        }
        previous_code = code;
        previous_timestamp = Some(timestamp);
    }
    if previous_code.is_some() {
        let last_timestamp = timestamps_s[frame_count - 1];
        push_color_segment(
            &mut segments,
            segment_start,
            last_timestamp + frame_step_s / 2.0,
            pulse_width_s,
            &segment_codes,
            frame_step_s,
        );
    }

    if segments.is_empty() {
        bail!("video did not contain any recognizable color-coded sync pulses");
    }

    Ok(segments)
}

fn merge_nearby_audio_segments(segments: Vec<PulseSegment>) -> Vec<PulseSegment> {
    let mut merged = Vec::<PulseSegment>::new();
    for segment in segments {
        match merged.last_mut() {
            Some(prior) if segment.start_s - prior.end_s <= MAX_AUDIO_PULSE_INTERNAL_GAP_S => {
                prior.end_s = segment.end_s;
                prior.duration_s = prior.end_s - prior.start_s;
            }
            _ => merged.push(segment),
        }
    }
    merged
}

fn push_color_segment(
    segments: &mut Vec<PulseSegment>,
    start_s: f64,
    observed_end_s: f64,
    pulse_width_s: f64,
    codes: &[u32],
    frame_step_s: f64,
) {
    let Some(code) = dominant_event_code(codes) else {
        return;
    };
    let observed_duration_s = observed_end_s - start_s;
    let max_observed_duration_s = (pulse_width_s * MAX_COLOR_OBSERVED_DURATION_MULTIPLIER)
        + MAX_COLOR_OBSERVED_DURATION_SLACK_S;
    if observed_duration_s > max_observed_duration_s {
        return;
    }
    let encoded_duration_s = pulse_width_s * f64::from(code);
    segments.push(PulseSegment {
        start_s,
        end_s: observed_end_s.max(start_s + frame_step_s / 2.0),
        duration_s: encoded_duration_s,
    });
}

fn dominant_event_code(codes: &[u32]) -> Option<u32> {
    let mut counts = std::collections::BTreeMap::<u32, usize>::new();
    for code in codes {
        *counts.entry(*code).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by(|(left_code, left_count), (right_code, right_count)| {
            left_count
                .cmp(right_count)
                .then_with(|| right_code.cmp(left_code))
        })
        .map(|(code, _)| code)
}

fn color_event_code_for_codes(frame: VideoColorFrame, event_codes: &[u32]) -> Option<u32> {
    let max = frame.r.max(frame.g).max(frame.b);
    let min = frame.r.min(frame.g).min(frame.b);
    if max < MIN_COLOR_PULSE_VALUE || max.saturating_sub(min) < MIN_COLOR_PULSE_SATURATION {
        return None;
    }

    event_codes
        .iter()
        .copied()
        .filter_map(|code| {
            color_for_event_code(code).map(|color| (code, color_distance_squared(frame, color)))
        })
        .min_by_key(|(_, distance)| *distance)
        .and_then(|(code, distance)| (distance <= MAX_COLOR_DISTANCE_SQUARED).then_some(code))
        .or_else(|| dominant_color_event_code(frame).filter(|code| event_codes.contains(code)))
}

fn dominant_color_event_code(frame: VideoColorFrame) -> Option<u32> {
    let r = i16::from(frame.r);
    let g = i16::from(frame.g);
    let b = i16::from(frame.b);

    if r - b >= DOMINANT_COLOR_MARGIN
        && g - b >= DOMINANT_COLOR_MARGIN
        && (r - g).abs() <= DOMINANT_COLOR_MARGIN * 3
    {
        return Some(4);
    }
    if r - g >= DOMINANT_COLOR_MARGIN && r - b >= DOMINANT_COLOR_MARGIN {
        return Some(1);
    }
    if g - r >= DOMINANT_COLOR_MARGIN && g - b >= DOMINANT_COLOR_MARGIN {
        return Some(2);
    }
    if b - r >= DOMINANT_COLOR_MARGIN && b - g >= DOMINANT_COLOR_MARGIN {
        return Some(3);
    }
    None
}

fn color_for_event_code(code: u32) -> Option<VideoColorFrame> {
    color_palette()
        .into_iter()
        .find_map(|(palette_code, color)| (palette_code == code).then_some(color))
}

fn color_palette() -> [(u32, VideoColorFrame); 16] {
    [
        (
            1,
            VideoColorFrame {
                r: 255,
                g: 45,
                b: 45,
            },
        ),
        (
            2,
            VideoColorFrame {
                r: 0,
                g: 230,
                b: 118,
            },
        ),
        (
            3,
            VideoColorFrame {
                r: 41,
                g: 121,
                b: 255,
            },
        ),
        (
            4,
            VideoColorFrame {
                r: 255,
                g: 179,
                b: 0,
            },
        ),
        (
            5,
            VideoColorFrame {
                r: 216,
                g: 27,
                b: 96,
            },
        ),
        (
            6,
            VideoColorFrame {
                r: 0,
                g: 188,
                b: 212,
            },
        ),
        (
            7,
            VideoColorFrame {
                r: 205,
                g: 220,
                b: 57,
            },
        ),
        (
            8,
            VideoColorFrame {
                r: 126,
                g: 87,
                b: 194,
            },
        ),
        (
            9,
            VideoColorFrame {
                r: 255,
                g: 112,
                b: 67,
            },
        ),
        (
            10,
            VideoColorFrame {
                r: 38,
                g: 166,
                b: 154,
            },
        ),
        (
            11,
            VideoColorFrame {
                r: 255,
                g: 64,
                b: 129,
            },
        ),
        (
            12,
            VideoColorFrame {
                r: 92,
                g: 107,
                b: 192,
            },
        ),
        (
            13,
            VideoColorFrame {
                r: 255,
                g: 235,
                b: 59,
            },
        ),
        (
            14,
            VideoColorFrame {
                r: 105,
                g: 240,
                b: 174,
            },
        ),
        (
            15,
            VideoColorFrame {
                r: 171,
                g: 71,
                b: 188,
            },
        ),
        (
            16,
            VideoColorFrame {
                r: 3,
                g: 169,
                b: 244,
            },
        ),
    ]
}

fn color_distance_squared(left: VideoColorFrame, right: VideoColorFrame) -> u32 {
    let dr = i32::from(left.r) - i32::from(right.r);
    let dg = i32::from(left.g) - i32::from(right.g);
    let db = i32::from(left.b) - i32::from(right.b);
    (dr * dr + dg * dg + db * db) as u32
}

pub fn detect_audio_onsets(
    samples: &[i16],
    sample_rate_hz: u32,
    window_ms: u32,
) -> Result<Vec<f64>> {
    Ok(detect_audio_segments(samples, sample_rate_hz, window_ms)?
        .into_iter()
        .map(|segment| segment.start_s)
        .collect())
}

pub(crate) fn detect_audio_segments(
    samples: &[i16],
    sample_rate_hz: u32,
    window_ms: u32,
) -> Result<Vec<PulseSegment>> {
    detect_audio_segments_with_optional_codes(samples, sample_rate_hz, window_ms, &[], 0.0)
}

pub(crate) fn detect_coded_audio_segments(
    samples: &[i16],
    sample_rate_hz: u32,
    window_ms: u32,
    event_codes: &[u32],
    pulse_width_s: f64,
) -> Result<Vec<PulseSegment>> {
    if pulse_width_s <= 0.0 {
        bail!("pulse width must stay positive");
    }
    if event_codes.is_empty() {
        bail!("event code list must not be empty");
    }
    if let Some(unsupported) = event_codes
        .iter()
        .find(|code| audio_frequency_for_event_code(**code).is_none())
    {
        bail!("event code {unsupported} has no audio tone signature");
    }

    detect_audio_segments_with_optional_codes(
        samples,
        sample_rate_hz,
        window_ms,
        event_codes,
        pulse_width_s,
    )
}

fn detect_audio_segments_with_optional_codes(
    samples: &[i16],
    sample_rate_hz: u32,
    window_ms: u32,
    event_codes: &[u32],
    pulse_width_s: f64,
) -> Result<Vec<PulseSegment>> {
    if samples.is_empty() {
        bail!("capture did not contain any audio samples");
    }
    if sample_rate_hz == 0 {
        bail!("audio sample rate must stay positive");
    }
    if window_ms == 0 {
        bail!("audio analysis window must stay positive");
    }

    let window_samples = ((sample_rate_hz as usize * window_ms as usize) / 1000).max(1);
    let amplitude_envelope = samples
        .chunks(window_samples)
        .map(|chunk| {
            let total: u64 = chunk
                .iter()
                .map(|sample| i32::from(*sample).unsigned_abs() as u64)
                .sum();
            total as f64 / chunk.len() as f64
        })
        .collect::<Vec<_>>();
    let tone_windows = samples
        .chunks(window_samples)
        .map(|chunk| strongest_probe_tone_window(chunk, sample_rate_hz, event_codes))
        .collect::<Vec<_>>();
    let tone_envelope = tone_windows
        .iter()
        .map(|window| window.level)
        .collect::<Vec<_>>();
    let envelope = choose_audio_detection_envelope(&amplitude_envelope, &tone_envelope);
    let peak = envelope.iter().copied().fold(0.0_f64, f64::max);
    if peak < MIN_AUDIO_PROBE_PEAK {
        bail!("audio probe peaks are too quiet to detect sync pulses");
    }
    let baseline = median(envelope.clone());
    let threshold = baseline + ((peak - baseline) * AUDIO_ENVELOPE_THRESHOLD_FRACTION);
    let sample_abs = samples
        .iter()
        .map(|sample| i32::from(*sample).unsigned_abs() as f64)
        .collect::<Vec<_>>();
    let sample_peak = sample_abs.iter().copied().fold(0.0_f64, f64::max);
    let sample_baseline = median(sample_abs.clone());
    let sample_threshold =
        sample_baseline + ((sample_peak - sample_baseline) * AUDIO_SAMPLE_THRESHOLD_FRACTION);
    let mut segments = Vec::new();
    let mut previous_active = false;
    let mut segment_start = 0usize;
    let mut segment_codes = Vec::<u32>::new();
    for (index, level) in envelope.iter().copied().enumerate() {
        let active = level >= threshold;
        if active && !previous_active {
            segment_start = index;
            segment_codes.clear();
        }
        if !event_codes.is_empty()
            && active
            && let Some(code) = tone_windows.get(index).and_then(|window| window.code)
        {
            segment_codes.push(code);
        }
        if previous_active && !active {
            push_audio_segment(
                &mut segments,
                samples,
                sample_rate_hz,
                window_samples,
                segment_start,
                index,
                sample_threshold,
                dominant_event_code(&segment_codes).map(|code| pulse_width_s * f64::from(code)),
            );
            segment_codes.clear();
        }
        previous_active = active;
    }
    if previous_active {
        push_audio_segment(
            &mut segments,
            samples,
            sample_rate_hz,
            window_samples,
            segment_start,
            envelope.len(),
            sample_threshold,
            dominant_event_code(&segment_codes).map(|code| pulse_width_s * f64::from(code)),
        );
    }

    if event_codes.is_empty() {
        Ok(merge_nearby_audio_segments(segments))
    } else {
        Ok(merge_nearby_coded_audio_segments(segments))
    }
}

fn choose_audio_detection_envelope(amplitude_envelope: &[f64], tone_envelope: &[f64]) -> Vec<f64> {
    let smoothed_amplitude = smooth_envelope(amplitude_envelope);
    let smoothed_tone = smooth_envelope(tone_envelope);
    let amplitude_peak = smoothed_amplitude.iter().copied().fold(0.0_f64, f64::max);
    let amplitude_baseline = median(smoothed_amplitude.clone());
    let tone_peak = smoothed_tone.iter().copied().fold(0.0_f64, f64::max);
    let tone_baseline = median(smoothed_tone.clone());
    let amplitude_contrast = (amplitude_peak - amplitude_baseline).max(0.0);
    let tone_contrast = (tone_peak - tone_baseline).max(0.0);

    if tone_peak >= MIN_TONE_ENVELOPE_PEAK
        && tone_contrast >= amplitude_contrast * MIN_TONE_CONTRAST_FRACTION_OF_AMPLITUDE
    {
        smoothed_tone
    } else {
        smoothed_amplitude
    }
}

#[derive(Clone, Copy, Debug)]
struct ProbeToneWindow {
    code: Option<u32>,
    level: f64,
}

fn strongest_probe_tone_window(
    samples: &[i16],
    sample_rate_hz: u32,
    event_codes: &[u32],
) -> ProbeToneWindow {
    let code_iter: Box<dyn Iterator<Item = u32> + '_> = if event_codes.is_empty() {
        Box::new(1..=AUDIO_TONE_FREQUENCIES_HZ.len() as u32)
    } else {
        Box::new(event_codes.iter().copied())
    };
    let mut candidates = code_iter
        .filter_map(|code| {
            audio_frequency_for_event_code(code)
                .map(|frequency_hz| (code, goertzel_level(samples, sample_rate_hz, frequency_hz)))
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|(_, left_level), (_, right_level)| right_level.total_cmp(left_level));

    let Some((code, level)) = candidates.first().copied() else {
        return ProbeToneWindow {
            code: None,
            level: 0.0,
        };
    };
    let runner_up = candidates.get(1).map(|(_, level)| *level).unwrap_or(0.0);
    ProbeToneWindow {
        code: (level >= MIN_TONE_ENVELOPE_PEAK
            && level >= runner_up * MIN_TONE_CODE_DOMINANCE_RATIO)
            .then_some(code),
        level,
    }
}

fn audio_frequency_for_event_code(code: u32) -> Option<f64> {
    AUDIO_TONE_FREQUENCIES_HZ
        .get(code.checked_sub(1)? as usize)
        .copied()
}

fn goertzel_level(samples: &[i16], sample_rate_hz: u32, frequency_hz: f64) -> f64 {
    if samples.is_empty() || sample_rate_hz == 0 {
        return 0.0;
    }
    let omega = 2.0 * std::f64::consts::PI * frequency_hz / f64::from(sample_rate_hz);
    let coefficient = 2.0 * omega.cos();
    let mut q1 = 0.0_f64;
    let mut q2 = 0.0_f64;
    for sample in samples {
        let q0 = f64::from(*sample) + coefficient * q1 - q2;
        q2 = q1;
        q1 = q0;
    }
    let power = q1 * q1 + q2 * q2 - coefficient * q1 * q2;
    power.max(0.0).sqrt() / samples.len() as f64
}

fn smooth_envelope(envelope: &[f64]) -> Vec<f64> {
    if envelope.len() < 3 {
        return envelope.to_vec();
    }

    (0..envelope.len())
        .map(|index| {
            let start = index.saturating_sub(1);
            let end = (index + 2).min(envelope.len());
            envelope[start..end].iter().sum::<f64>() / (end - start) as f64
        })
        .collect()
}

pub(super) fn edge_midpoint(previous_s: f64, current_s: f64) -> f64 {
    previous_s + ((current_s - previous_s) / 2.0)
}

pub(super) fn window_segment(
    samples: &[i16],
    sample_rate_hz: u32,
    window_samples: usize,
    start_window_index: usize,
    end_window_index_exclusive: usize,
    sample_threshold: f64,
) -> PulseSegment {
    let start_sample = start_window_index.saturating_mul(window_samples);
    let end_sample = end_window_index_exclusive
        .saturating_mul(window_samples)
        .min(samples.len());

    let refined_start_sample = samples[start_sample..end_sample]
        .iter()
        .position(|sample| i32::from(*sample).unsigned_abs() as f64 >= sample_threshold)
        .map(|offset| start_sample + offset)
        .unwrap_or(start_sample);
    let refined_end_sample = samples[start_sample..end_sample]
        .iter()
        .rposition(|sample| i32::from(*sample).unsigned_abs() as f64 >= sample_threshold)
        .map(|offset| start_sample + offset + 1)
        .unwrap_or(end_sample);

    let start_s = refined_start_sample as f64 / f64::from(sample_rate_hz);
    let end_s = refined_end_sample.max(refined_start_sample + 1) as f64 / f64::from(sample_rate_hz);
    PulseSegment {
        start_s,
        end_s,
        duration_s: end_s - start_s,
    }
}

#[allow(clippy::too_many_arguments)]
fn push_audio_segment(
    segments: &mut Vec<PulseSegment>,
    samples: &[i16],
    sample_rate_hz: u32,
    window_samples: usize,
    start_window_index: usize,
    end_window_index_exclusive: usize,
    sample_threshold: f64,
    encoded_duration_s: Option<f64>,
) {
    let mut segment = window_segment(
        samples,
        sample_rate_hz,
        window_samples,
        start_window_index,
        end_window_index_exclusive,
        sample_threshold,
    );
    if let Some(encoded_duration_s) = encoded_duration_s {
        segment.duration_s = encoded_duration_s;
    }
    segments.push(segment);
}

fn merge_nearby_coded_audio_segments(segments: Vec<PulseSegment>) -> Vec<PulseSegment> {
    let mut merged = Vec::<PulseSegment>::new();
    for segment in segments {
        match merged.last_mut() {
            Some(prior) if segment.start_s - prior.end_s <= MAX_AUDIO_PULSE_INTERNAL_GAP_S => {
                prior.end_s = segment.end_s;
                prior.duration_s = prior.duration_s.max(segment.duration_s);
            }
            _ => merged.push(segment),
        }
    }
    merged
}

pub(super) fn median_frame_step_seconds(timestamps_s: &[f64]) -> f64 {
    let diffs = timestamps_s
        .windows(2)
        .filter_map(|pair| {
            let diff = pair[1] - pair[0];
            (diff.is_finite() && diff > 0.0).then_some(diff)
        })
        .collect::<Vec<_>>();
    median(diffs)
}

pub(super) fn median(mut values: Vec<f64>) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|left, right| left.total_cmp(right));
    let mid = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[mid - 1] + values[mid]) / 2.0
    } else {
        values[mid]
    }
}
