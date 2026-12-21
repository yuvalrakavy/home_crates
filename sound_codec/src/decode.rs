//! Decodes a source piece by piece, so a small file that declares hours, or unpacks to gigabytes,
//! costs no more than the limit does. The decoded sound is held until the end, about 21 MB a minute
//! of stereo, because its loudness is known only then (`level`).

use crate::resample::{Filter, Resampler};
use crate::{SoundError, MAX_SECONDS, RATE};
use rusty_mp3::{Mp3Encoder, Mp3EncoderConfig};
use std::io::Cursor;
use symphonia::core::audio::{AudioBufferRef, Channels, SampleBuffer, SignalSpec};
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Rates outside these are no sound anyone records, and a filter for them would be huge.
const RATES: std::ops::RangeInclusive<u32> = 4_000..=384_000;

/// What the bytes are not, or `None` when they look like an accepted format.
fn unsupported(b: &[u8]) -> Option<&'static str> {
    let at = |o: usize, s: &[u8]| b.get(o..o + s.len()) == Some(s);
    if at(0, b"OggS") {
        let head = &b[..b.len().min(512)];
        return head.windows(8).any(|w| w == b"OpusHead").then_some("Opus");
    }
    let known = (at(0, b"RIFF") && at(8, b"WAVE"))
        || at(0, b"ID3")
        || at(0, b"fLaC")
        || at(4, b"ftyp")
        || (b.len() > 1 && b[0] == 0xFF && b[1] & 0xE0 == 0xE0);
    if known {
        None
    } else if at(0, &[0x1A, 0x45, 0xDF, 0xA3]) {
        Some("WebM")
    } else {
        Some("this kind of file")
    }
}

/// Returns `source` as MP3 in the stored rate and bit rate, with the encoder's description frame.
pub fn encode(source: &[u8]) -> Result<Vec<u8>, SoundError> {
    if let Some(what) = unsupported(source) {
        return Err(SoundError::Unsupported(what.into()));
    }
    let damaged = |e: Error| SoundError::Damaged(e.to_string());
    let stream = MediaSourceStream::new(Box::new(Cursor::new(source.to_vec())), MediaSourceStreamOptions::default());
    let options = FormatOptions { enable_gapless: true, ..Default::default() };
    let mut format = symphonia::default::get_probe()
        .format(&Hint::new(), stream, &options, &MetadataOptions::default())
        .map_err(|e| match e {
            Error::Unsupported(_) => SoundError::Unsupported("this kind of file".into()),
            e => damaged(e),
        })?
        .format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && t.codec_params.sample_rate.is_some())
        .ok_or(SoundError::NoAudio)?;
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|_| SoundError::Unsupported("the audio inside this file".into()))?;

    let mut out: Option<Output> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            // A cut file ends in an I/O error, as a whole one does.
            Err(Error::IoError(_) | Error::ResetRequired) => break,
            Err(e) => return Err(damaged(e)),
        };
        if packet.track_id() != id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(audio) if audio.frames() > 0 => {
                if out.is_none() {
                    out = Some(Output::new(*audio.spec())?);
                }
                out.as_mut().expect("set above").push(audio)?;
            }
            // A damaged packet is a short gap in the sound, not the end of it.
            Ok(_) | Err(Error::DecodeError(_)) => {}
            Err(Error::IoError(_)) => break,
            Err(e) => return Err(damaged(e)),
        }
    }
    out.ok_or(SoundError::NoAudio)?.finish()
}

struct Output {
    spec: SignalSpec,
    /// The share of every source channel in each output channel.
    mix: Vec<Vec<f32>>,
    resamplers: Vec<Resampler>,
    encoder: Mp3Encoder,
    /// Source samples, one channel.
    taken: u64,
    /// The decoded sound at 44.1 kHz, one vector a channel, waiting for its level.
    held: Vec<Vec<f32>>,
    mp3: Vec<u8>,
}

impl Output {
    fn new(spec: SignalSpec) -> Result<Output, SoundError> {
        if !RATES.contains(&spec.rate) {
            return Err(SoundError::Unsupported(format!("a sample rate of {} Hz", spec.rate)));
        }
        let mix = mix(spec.channels);
        let filter = Filter::new(spec.rate);
        let resamplers = mix.iter().map(|_| Resampler::new(filter.clone())).collect();
        let bitrate_kbps = if mix.len() == 1 { 96 } else { 160 };
        let encoder = Mp3Encoder::new(Mp3EncoderConfig { bitrate_kbps, vbr_quality: None });
        let held = vec![Vec::new(); mix.len()];
        Ok(Output { spec, mix, resamplers, encoder, taken: 0, held, mp3: Vec::new() })
    }

    fn push(&mut self, audio: AudioBufferRef) -> Result<(), SoundError> {
        if *audio.spec() != self.spec {
            return Err(SoundError::Damaged("its sample rate or channels change halfway".into()));
        }
        self.taken += audio.frames() as u64;
        if self.taken > MAX_SECONDS * self.spec.rate as u64 {
            return Err(SoundError::TooLong);
        }
        let mut buffer = SampleBuffer::<f32>::new(audio.capacity() as u64, self.spec);
        buffer.copy_interleaved_ref(audio);
        let count = self.spec.channels.count();
        let mut mono = Vec::with_capacity(buffer.len() / count);
        for (channel, weights) in self.mix.iter().enumerate() {
            mono.clear();
            mono.extend(buffer.samples().chunks_exact(count).map(|s| s.iter().zip(weights).map(|(a, w)| a * w).sum::<f32>()));
            self.resamplers[channel].push(&mono, &mut self.held[channel]);
        }
        Ok(())
    }

    fn give(&mut self, made: Vec<Vec<f32>>) -> Result<(), SoundError> {
        let channels = made.len();
        let mut pcm = Vec::with_capacity(made[0].len() * channels);
        for i in 0..made[0].len() {
            pcm.extend(made.iter().map(|c| c[i].clamp(-1.0, 1.0)));
        }
        if !pcm.is_empty() {
            self.encoder
                .push_pcm_f32(&pcm, channels as _, RATE)
                .map_err(|e| SoundError::Damaged(format!("encoding failed: {e}")))?;
        }
        while let Ok(packet) = self.encoder.next_packet() {
            self.mp3.extend_from_slice(&packet);
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Vec<u8>, SoundError> {
        let mut held = std::mem::take(&mut self.held);
        for (r, m) in self.resamplers.iter_mut().zip(&mut held) {
            r.finish(m);
        }
        crate::level::level(&mut held);
        self.give(held)?;
        self.encoder.finish();
        self.give(vec![Vec::new(); self.mix.len()])?;
        Ok(self.mp3)
    }
}

/// Mono and stereo as they are. More channels become stereo: the centre and the channels of a side
/// at 0.7 of the front ones, the low-frequency channel left out, all scaled so the sum cannot clip.
fn mix(channels: Channels) -> Vec<Vec<f32>> {
    match channels.count() {
        0 | 1 => return vec![vec![1.0]],
        2 => return vec![vec![1.0, 0.0], vec![0.0, 1.0]],
        _ => {}
    }
    let left = Channels::REAR_LEFT | Channels::SIDE_LEFT | Channels::FRONT_LEFT_CENTRE | Channels::TOP_FRONT_LEFT | Channels::TOP_REAR_LEFT;
    let right = Channels::REAR_RIGHT | Channels::SIDE_RIGHT | Channels::FRONT_RIGHT_CENTRE | Channels::TOP_FRONT_RIGHT | Channels::TOP_REAR_RIGHT;
    let side = |front: Channels, near: Channels, far: Channels| {
        let mut w: Vec<f32> = channels
            .iter()
            .map(|c| match c {
                c if c == front => 1.0,
                Channels::LFE1 | Channels::LFE2 => 0.0,
                c if far.contains(c) || c == Channels::FRONT_LEFT || c == Channels::FRONT_RIGHT => 0.0,
                c if near.contains(c) => 0.7,
                _ => 0.7,
            })
            .collect();
        let sum: f32 = w.iter().sum();
        if sum > 0.0 {
            w.iter_mut().for_each(|v| *v /= sum);
        }
        w
    };
    vec![side(Channels::FRONT_LEFT, left, right), side(Channels::FRONT_RIGHT, right, left)]
}
