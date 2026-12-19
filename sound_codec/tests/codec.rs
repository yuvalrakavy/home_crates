//! The promises of the stored format, one test each. The fixtures are 1.5 s tones, 440 Hz in the
//! left (or only) channel and 880 Hz in the right one, made with ffmpeg.

use sound_codec::{convert, read, Sound, SoundError};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// Decodes with a decoder other than the one `convert` reads with.
fn pcm(sound: &Sound) -> Vec<Vec<f32>> {
    let mut decoder = rusty_mp3::Mp3Decoder::new();
    decoder.push(&sound.bytes);
    decoder.flush();
    let channels = sound.info.channels as usize;
    let mut out = vec![Vec::new(); channels];
    while let Ok(frame) = decoder.next_frame() {
        for (i, s) in frame.samples.iter().enumerate() {
            out[i % channels].push(*s);
        }
    }
    out
}

/// The amplitude of one frequency in the middle second of a 44.1 kHz signal.
fn level(samples: &[f32], hz: f32) -> f32 {
    let mid = &samples[samples.len() / 2 - 11_025..samples.len() / 2 + 11_025];
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (i, s) in mid.iter().enumerate() {
        let a = 2.0 * std::f64::consts::PI * hz as f64 * i as f64 / 44_100.0;
        re += *s as f64 * a.cos();
        im += *s as f64 * a.sin();
    }
    (2.0 * (re * re + im * im).sqrt() / mid.len() as f64) as f32
}

fn wav(rate: u32, channels: u16, samples: usize) -> Vec<u8> {
    let data = samples * channels as usize * 2;
    let mut w = Vec::with_capacity(44 + data);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&channels.to_le_bytes());
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
    w.extend_from_slice(&(channels * 2).to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(data as u32).to_le_bytes());
    w.resize(44 + data, 0);
    w
}

#[test]
fn every_accepted_format_keeps_its_length_channels_and_content() {
    for (name, channels) in [
        ("stereo_48k.wav", 2),
        ("stereo_48k.flac", 2),
        ("stereo_48k.m4a", 2),
        ("stereo_48k.aac", 2),
        ("stereo_48k.ogg", 2),
        ("mono_24k.wav", 1),
        ("mono_22k.mp3", 1),
    ] {
        let sound = convert(&fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(sound.info.channels, channels, "{name}: channels");
        assert!((1500..=1700).contains(&sound.info.length_ms), "{name}: {} ms", sound.info.length_ms);
        let pcm = pcm(&sound);
        let left = level(&pcm[0], 440.0);
        assert!((0.36..0.44).contains(&left), "{name}: the 440 Hz tone is at {left}, not 0.4");
        if channels == 2 {
            let right = level(&pcm[1], 880.0);
            assert!((0.36..0.44).contains(&right), "{name}: the 880 Hz tone is at {right}, not 0.4");
            assert!(level(&pcm[0], 880.0) < 0.01, "{name}: the channels are mixed up");
        }
    }
}

#[test]
fn the_stored_bit_rate_is_96_for_mono_and_160_for_stereo() {
    // 1152 samples a frame: 96 kbps is 313 or 314 bytes, 160 kbps 522 or 523.
    for (name, frame) in [("mono_24k.wav", 313..=314), ("stereo_48k.wav", 522..=523)] {
        let sound = convert(&fixture(name)).unwrap();
        let mean = sound.bytes.len() / sound.info.frames as usize;
        assert!(frame.contains(&mean), "{name}: {mean} bytes a frame");
    }
}

#[test]
fn more_than_two_channels_become_stereo() {
    let sound = convert(&fixture("surround.flac")).unwrap();
    assert_eq!(sound.info.channels, 2);
    let pcm = pcm(&sound);
    assert!(level(&pcm[0], 440.0) > 0.05, "the front left channel is lost");
    assert!(level(&pcm[1], 880.0) > 0.05, "the front right channel is lost");
}

#[test]
fn a_stored_sound_is_stored_again_unchanged() {
    for name in ["mono_24k.wav", "stereo_48k.flac"] {
        let first = convert(&fixture(name)).unwrap();
        let again = convert(&first.bytes).unwrap();
        assert!(first.bytes == again.bytes, "{name}: the bytes changed");
        assert_eq!(first.info, again.info, "{name}");
        assert_eq!(read(&first.bytes).unwrap(), first.info, "{name}: read and convert disagree");
    }
}

#[test]
fn tags_are_removed_and_the_audio_frames_kept() {
    let tagged = fixture("stored_rate_tagged.mp3");
    assert!(tagged.starts_with(b"ID3") && tagged[tagged.len() - 128..].starts_with(b"TAG"));
    assert!(matches!(read(&tagged), Err(SoundError::NotStored)), "read accepted a tagged file");
    let sound = convert(&tagged).unwrap();
    for tag in [&b"ID3"[..], b"TAG", b"Info", b"Xing", b"Tone"] {
        assert!(!sound.bytes.windows(tag.len()).any(|w| w == tag), "{} is left", String::from_utf8_lossy(tag));
    }
    let at = tagged.windows(64).position(|w| w == &sound.bytes[..64]);
    assert!(at.is_some(), "the frames were encoded again");
    read(&sound.bytes).unwrap();
}

#[test]
fn read_accepts_only_the_stored_format() {
    for name in ["mono_22k.mp3", "stereo_48k.wav", "stereo_48k.m4a"] {
        assert!(matches!(read(&fixture(name)), Err(SoundError::NotStored)), "{name}");
    }
    let stored = convert(&fixture("mono_24k.wav")).unwrap().bytes;
    // An encoder's description frame looks like audio; only the word inside it tells.
    let tagged = fixture("stored_rate_tagged.mp3");
    let at = tagged.windows(4).position(|w| w == b"Info" || w == b"Xing").unwrap() - 21;
    assert_eq!(tagged[at..at + 2], [0xFF, 0xFB], "the fixture's description frame");
    assert!(matches!(read(&tagged[at..tagged.len() - 128]), Err(SoundError::NotStored)), "a description frame");
    assert!(matches!(read(&stored[..stored.len() - 1]), Err(SoundError::NotStored)), "a cut last frame");
    assert!(matches!(read(&[]), Err(SoundError::Empty)));
}

#[test]
fn what_is_not_accepted_is_refused_with_its_reason() {
    assert!(matches!(convert(&[]), Err(SoundError::Empty)));
    assert!(matches!(convert(b"The door is open"), Err(SoundError::Unsupported(_))));
    match convert(&fixture("opus.ogg")) {
        Err(SoundError::Unsupported(what)) => assert!(what.contains("Opus"), "{what}"),
        other => panic!("Opus: {other:?}"),
    }
    assert!(matches!(convert(&wav(44_100, 1, 0)), Err(SoundError::NoAudio)));
    let mut large = wav(44_100, 1, 44_100);
    large.resize(32 * 1024 * 1024 + 1, 0);
    assert!(matches!(convert(&large), Err(SoundError::TooLarge)));
}

#[test]
fn ten_minutes_is_accepted_and_stored_again_and_one_sample_more_is_refused() {
    let limit = 8_000 * 600;
    let sound = convert(&wav(8_000, 1, limit)).unwrap();
    assert!((600_000..=600_200).contains(&sound.info.length_ms), "{} ms", sound.info.length_ms);
    assert_eq!(convert(&sound.bytes).unwrap().bytes.len(), sound.bytes.len());
    assert!(matches!(convert(&wav(8_000, 1, limit + 1)), Err(SoundError::TooLong)));
    let mut longer = sound.bytes.clone();
    longer.extend_from_slice(&sound.bytes);
    assert!(matches!(convert(&longer), Err(SoundError::TooLong)), "a stored sound past the limit");
    assert!(matches!(read(&longer), Err(SoundError::TooLong)));
}

#[test]
fn a_sound_shorter_than_one_frame_is_a_sound() {
    let sound = convert(&wav(44_100, 1, 100)).unwrap();
    assert!(sound.info.frames >= 1 && sound.info.length_ms < 200, "{:?}", sound.info);
    read(&sound.bytes).unwrap();
    // Fewer samples than the resampler holds back.
    convert(&wav(24_000, 1, 10)).expect("ten samples at another rate");
}

#[test]
fn a_damaged_file_never_panics() {
    for name in ["stereo_48k.wav", "stereo_48k.flac", "stereo_48k.m4a", "stereo_48k.aac", "stereo_48k.ogg", "mono_22k.mp3"] {
        let good = fixture(name);
        for cut in [5, 40, 200, good.len() / 2] {
            let _ = convert(&good[..cut]);
        }
        for step in [7, 61, 503] {
            let mut bad = good.clone();
            for b in bad.iter_mut().skip(30).step_by(step) {
                *b ^= 0x5a;
            }
            let _ = convert(&bad);
            let _ = read(&bad);
        }
    }
}
