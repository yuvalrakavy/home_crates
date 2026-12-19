//! A streaming windowed-sinc resampler to 44.1 kHz, one channel.

use crate::RATE;
use std::sync::Arc;

/// Zero crossings of the sinc on each side.
const HALF: usize = 24;

/// The filter for one rate, shared by the channels.
pub struct Filter {
    /// Output position advances by `step / phases` input samples.
    phases: usize,
    step: usize,
    taps: usize,
    table: Vec<f32>,
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

impl Filter {
    pub fn new(rate: u32) -> Arc<Filter> {
        let g = gcd(RATE as usize, rate as usize);
        let (phases, step) = (RATE as usize / g, rate as usize / g);
        // Going down, the cut-off follows the new rate, and the filter widens by the same factor.
        let cutoff = (RATE as f64 / rate as f64).min(1.0) * 0.95;
        let half = (HALF as f64 / cutoff).ceil() as usize;
        let taps = 2 * half;
        let mut table = Vec::with_capacity(phases * taps);
        for p in 0..phases {
            let frac = p as f64 / phases as f64;
            let row: Vec<f64> = (0..taps)
                .map(|t| {
                    let x = t as f64 - (half as f64 - 1.0) - frac;
                    let a = std::f64::consts::PI * x * cutoff;
                    let sinc = if a.abs() < 1e-9 { 1.0 } else { a.sin() / a };
                    let w = (x / half as f64).clamp(-1.0, 1.0);
                    let pi = std::f64::consts::PI;
                    sinc * (0.42 + 0.5 * (pi * w).cos() + 0.08 * (2.0 * pi * w).cos())
                })
                .collect();
            // Every phase passes a constant signal at exactly its level.
            let sum: f64 = row.iter().sum();
            table.extend(row.iter().map(|v| (v / sum) as f32));
        }
        Arc::new(Filter { phases, step, taps, table })
    }
}

pub struct Resampler {
    filter: Arc<Filter>,
    /// Input not yet used up; begins with silence so the output starts at the first sample.
    input: Vec<f32>,
    at: usize,
    phase: usize,
    taken: u64,
    given: u64,
}

impl Resampler {
    pub fn new(filter: Arc<Filter>) -> Resampler {
        let lead = filter.taps / 2 - 1;
        Resampler { filter, input: vec![0.0; lead], at: 0, phase: 0, taken: 0, given: 0 }
    }

    pub fn push(&mut self, samples: &[f32], out: &mut Vec<f32>) {
        self.taken += samples.len() as u64;
        if self.filter.phases == 1 && self.filter.step == 1 {
            out.extend_from_slice(samples);
            return;
        }
        self.input.extend_from_slice(samples);
        self.run(u64::MAX, out);
    }

    /// Gives what is still owed for the samples pushed.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        if self.filter.phases == 1 && self.filter.step == 1 {
            return;
        }
        let owed = (self.taken * self.filter.phases as u64).div_ceil(self.filter.step as u64);
        self.input.resize(self.input.len() + self.filter.taps, 0.0);
        self.run(owed, out);
    }

    fn run(&mut self, until: u64, out: &mut Vec<f32>) {
        let f = &self.filter;
        while self.given < until && self.at + f.taps <= self.input.len() {
            let row = &f.table[self.phase * f.taps..][..f.taps];
            let window = &self.input[self.at..][..f.taps];
            out.push(row.iter().zip(window).map(|(a, b)| a * b).sum());
            self.given += 1;
            self.phase += f.step;
            self.at += self.phase / f.phases;
            self.phase %= f.phases;
        }
        let used = self.at.min(self.input.len());
        self.input.drain(..used);
        self.at -= used;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_keeps_its_level_and_length_in_any_chunks() {
        for rate in [8_000u32, 11_025, 22_050, 24_000, 44_100, 48_000, 96_000, 44_056] {
            let input: Vec<f32> =
                (0..rate).map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / rate as f32).sin()).collect();
            let run = |chunk: usize| {
                let mut r = Resampler::new(Filter::new(rate));
                let mut out = Vec::new();
                for c in input.chunks(chunk) {
                    r.push(c, &mut out);
                }
                r.finish(&mut out);
                out
            };
            let out = run(1000);
            assert_eq!(out.len(), 44_100, "{rate}: length");
            assert!(out == run(7), "{rate}: the chunk size changes the result");
            let worst = (1000..43_000)
                .map(|i| (out[i] - (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 44_100.0).sin()).abs())
                .fold(0.0, f32::max);
            assert!(worst < 0.01, "{rate}: off by {worst}");
        }
    }

    #[test]
    fn what_44_1_khz_cannot_hold_is_filtered_out() {
        let input: Vec<f32> =
            (0..96_000).map(|i| (2.0 * std::f64::consts::PI * 30_000.0 * i as f64 / 96_000.0).sin() as f32).collect();
        let mut r = Resampler::new(Filter::new(96_000));
        let mut out = Vec::new();
        r.push(&input, &mut out);
        let peak = out[1000..40_000].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak < 0.001, "a 30 kHz tone is heard at {peak}");
    }
}
