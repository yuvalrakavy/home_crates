//! Brings a converted sound to one loudness, so a message from a phone, an upload and a generated
//! voice play alike. One gain for the whole sound, measured as EBU R128 integrated loudness, then
//! a peak limiter for the few samples the gain pushes past the ceiling.

use crate::RATE;

/// The loudness every converted sound is brought to: streaming services' level for music.
pub const TARGET_LUFS: f64 = -14.0;
/// A quiet recording is lifted by at most this, which limits how far its background noise rises.
pub const MAX_GAIN_DB: f64 = 20.0;
/// The limiter's ceiling for a sample. Lower than the -1 dBTP aimed at, for the peaks between
/// samples and the encoder's own overshoot. It judges samples, not the true peak: sharp content near
/// 11 kHz can still peak up to about 2 dB higher between samples (a limit, not guarded).
const CEILING_DBFS: f32 = -2.0;
/// The limiter starts turning down this many samples (5 ms) before a peak...
const ATTACK: usize = 220;
/// ...and comes back over this many (50 ms) after it.
const RELEASE: usize = 2_205;

/// Levels `channels` (44.1 kHz, the same length each) in place.
pub fn level(channels: &mut [Vec<f32>]) {
    let Some(loudness) = measure(channels) else { return };
    let gain = 10f32.powf(((TARGET_LUFS - loudness).min(MAX_GAIN_DB) / 20.0) as f32);
    for c in channels.iter_mut() {
        for s in c.iter_mut() {
            *s *= gain;
        }
    }
    limit(channels, 10f32.powf(CEILING_DBFS / 20.0));
}

/// R128 measures in 0.4 s blocks; a shorter sound is measured repeated to this length, so a short
/// chime is levelled like a long one.
const SHORTEST_MEASURED: usize = RATE as usize * 2 / 5;

/// Integrated loudness in LUFS; `None` for silence: EBU R128's own gate leaves out everything under
/// -70 LUFS, so silence measures as nothing.
fn measure(channels: &[Vec<f32>]) -> Option<f64> {
    if channels.is_empty() || channels[0].is_empty() {
        return None;
    }
    let mut meter = ebur128::EbuR128::new(channels.len() as u32, RATE, ebur128::Mode::I).ok()?;
    let planes: Vec<&[f32]> = channels.iter().map(|c| c.as_slice()).collect();
    let mut fed = 0;
    while fed < SHORTEST_MEASURED.max(1) {
        meter.add_frames_planar_f32(&planes).ok()?;
        fed += channels[0].len();
    }
    meter.loudness_global().ok().filter(|l| l.is_finite())
}

/// Turns down only where a sample would pass `ceiling`: a gain that reaches its low point by the
/// peak, ramping down over `ATTACK` samples before it and back up over `RELEASE` after it.
fn limit(channels: &mut [Vec<f32>], ceiling: f32) {
    let n = channels[0].len();
    let mut gain: Vec<f32> = (0..n)
        .map(|i| {
            let peak = channels.iter().map(|c| c[i].abs()).fold(0.0f32, f32::max);
            if peak > ceiling { ceiling / peak } else { 1.0 }
        })
        .collect();
    if gain.iter().all(|g| *g >= 1.0) {
        return;
    }
    let down = 1.0 / ATTACK as f32;
    for i in (0..n.saturating_sub(1)).rev() {
        gain[i] = gain[i].min(gain[i + 1] + down);
    }
    let up = 1.0 / RELEASE as f32;
    for i in 1..n {
        gain[i] = gain[i].min(gain[i - 1] + up);
    }
    for c in channels.iter_mut() {
        for (s, g) in c.iter_mut().zip(&gain) {
            *s *= g;
        }
    }
}
