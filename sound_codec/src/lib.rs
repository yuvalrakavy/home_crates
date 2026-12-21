//! One stored format for short sounds.
//!
//! [`convert`] takes a sound in a common format and returns it in the stored format; [`read`]
//! describes bytes that are already in it. The stored format is MP3, MPEG-1 Layer III, 44.1 kHz,
//! constant bit rate, 96 kbps mono or 160 kbps stereo, and holds only whole audio frames: no ID3
//! and no Xing/Info tag.
//!
//! Converting a stored sound again returns the same bytes.
//!
//! A sound that is converted, not passed through, is brought to one loudness: -14 LUFS, true peak at
//! most -1 dBTP, lifted by at most 20 dB; silence keeps its level. A sound under 0.4 s is measured repeated.

mod decode;
mod frames;
mod level;
mod resample;

/// The largest source [`convert`] takes.
pub const MAX_SOURCE_BYTES: usize = 32 * 1024 * 1024;
/// The longest source [`convert`] takes, in seconds.
pub const MAX_SECONDS: u64 = 600;
/// The most frames a stored sound has. Encoding pads the end, so this is a little over
/// [`MAX_SECONDS`].
pub const MAX_FRAMES: u32 = 22_975;

pub(crate) const RATE: u32 = 44_100;
pub(crate) const FRAME_SAMPLES: u64 = 1_152;

/// What is known of a stored sound without its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoundInfo {
    pub length_ms: u32,
    /// 1 or 2.
    pub channels: u8,
    pub frames: u32,
}

/// A sound in the stored format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sound {
    pub bytes: Vec<u8>,
    pub info: SoundInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SoundError {
    #[error("the sound is empty")]
    Empty,
    #[error("the file is larger than 32 MB")]
    TooLarge,
    #[error("the sound is longer than 10 minutes")]
    TooLong,
    #[error("{0} is not supported; use WAV, MP3, M4A, FLAC or Ogg Vorbis")]
    Unsupported(String),
    #[error("the file holds no audio")]
    NoAudio,
    #[error("the file is damaged: {0}")]
    Damaged(String),
    #[error("the bytes are not a sound in the stored format")]
    NotStored,
}

/// Returns `source` in the stored format. The format of `source` is found from its bytes.
pub fn convert(source: &[u8]) -> Result<Sound, SoundError> {
    if source.is_empty() {
        return Err(SoundError::Empty);
    }
    if source.len() > MAX_SOURCE_BYTES {
        return Err(SoundError::TooLarge);
    }
    let untagged = frames::without_tags(source);
    match read(untagged) {
        Ok(info) => return Ok(Sound { bytes: untagged.to_vec(), info }),
        Err(SoundError::TooLong) => return Err(SoundError::TooLong),
        Err(_) => {}
    }
    let encoded = decode::encode(source)?;
    let bytes = frames::without_tags(&encoded).to_vec();
    let info = read(&bytes).map_err(|e| SoundError::Damaged(format!("encoding failed: {e}")))?;
    Ok(Sound { bytes, info })
}

/// Describes bytes that are already in the stored format. Never decodes or encodes.
pub fn read(bytes: &[u8]) -> Result<SoundInfo, SoundError> {
    if bytes.is_empty() {
        return Err(SoundError::Empty);
    }
    let (frames, channels) = frames::count(bytes).ok_or(SoundError::NotStored)?;
    if frames > MAX_FRAMES {
        return Err(SoundError::TooLong);
    }
    let length_ms = (frames as u64 * FRAME_SAMPLES * 1000 / RATE as u64) as u32;
    Ok(SoundInfo { length_ms, channels, frames })
}
