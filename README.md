# home_crates

Rust libraries shared by the programs of a home automation system: its object store and the bridges that connect
devices and services to it over MQTT.

| Crate | What it does |
|---|---|
| [`sound_codec`](sound_codec) | Turns a short sound in a common format into one stored format, and describes it |

## sound_codec

```rust
let sound = sound_codec::convert(&std::fs::read("doorbell.wav")?)?;
println!("{} ms, {} channel(s)", sound.info.length_ms, sound.info.channels);
std::fs::write("doorbell.mp3", &sound.bytes)?;
```

- **The stored format** is MP3, MPEG-1 Layer III, 44.1 kHz, constant bit rate: 96 kbps mono or 160 kbps stereo. It holds
  only whole audio frames, with no ID3 or Xing/Info tag.
- **Accepted:** WAV, MP3, M4A/AAC, FLAC and Ogg Vorbis, found from the bytes. At most 32 MB and 10 minutes.
- **`convert` changes nothing that is already stored:** a sound in the stored format comes back with the same bytes.
- **`read`** describes a sound in the stored format and refuses anything else. It never decodes or encodes.

It is pure Rust. Decoding is [symphonia](https://crates.io/crates/symphonia), encoding is
[rusty_mp3](https://crates.io/crates/rusty_mp3).

**Building:** audio code is tens of times slower without optimisation. In a program that uses this crate, give the
development build `opt-level = 2` for `sound_codec`, `rusty_mp3` and the `symphonia` crates.

Tests: `cargo nextest run`.
