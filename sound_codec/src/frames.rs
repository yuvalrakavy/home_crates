//! The stored format's frames, and the tags around them.

/// A frame of the stored format at the start of `b`: its length in bytes and its channels.
fn frame(b: &[u8]) -> Option<(usize, u8)> {
    let h = b.get(..4)?;
    // Sync, MPEG-1, Layer III. The last bit says whether a CRC follows; both are fine.
    if h[0] != 0xFF || h[1] & 0xFE != 0xFA {
        return None;
    }
    // 44.1 kHz is index 0.
    if h[2] & 0x0C != 0 {
        return None;
    }
    let channels = if h[3] >> 6 == 3 { 1 } else { 2 };
    let kbps = match (h[2] >> 4, channels) {
        (7, 1) => 96,
        (10, 2) => 160,
        _ => return None,
    };
    let padding = (h[2] >> 1 & 1) as usize;
    Some((144 * kbps * 1000 / 44_100 + padding, channels))
}

/// The number of frames and the channels, when `b` is nothing but whole audio frames of the
/// stored format, all with the same channels.
pub fn count(b: &[u8]) -> Option<(u32, u8)> {
    let (_, channels) = frame(b)?;
    if is_info_frame(b) {
        return None;
    }
    let (mut at, mut frames) = (0, 0);
    while at < b.len() {
        let (len, c) = frame(&b[at..])?;
        if c != channels || at + len > b.len() {
            return None;
        }
        at += len;
        frames += 1;
    }
    Some((frames, channels))
}

/// Whether the first frame of `b` is an encoder's description (`Xing`, `Info`, `VBRI`) in place of audio.
fn is_info_frame(b: &[u8]) -> bool {
    let Some((len, channels)) = frame(b) else { return false };
    let crc = if b[1] & 1 == 0 { 2 } else { 0 };
    let side = if channels == 1 { 17 } else { 32 };
    let at = |offset: usize| b.get(..len).and_then(|f| f.get(offset..offset + 4));
    matches!(at(4 + crc + side), Some(b"Xing" | b"Info")) || at(4 + 32) == Some(b"VBRI")
}

/// `b` without its ID3v2 tags and description frame at the start, and its ID3v1 and APE tags at the end.
pub fn without_tags(mut b: &[u8]) -> &[u8] {
    while b.len() >= 10 && b.starts_with(b"ID3") && b[6..10].iter().all(|s| s & 0x80 == 0) {
        let size = b[6..10].iter().fold(0usize, |n, s| n << 7 | *s as usize);
        let footer = if b[5] & 0x10 != 0 { 10 } else { 0 };
        b = b.get(10 + size + footer..).unwrap_or_default();
    }
    if b.len() >= 128 && b[b.len() - 128..].starts_with(b"TAG") {
        b = &b[..b.len() - 128];
    }
    if b.len() >= 32 && b[b.len() - 32..].starts_with(b"APETAGEX") {
        let footer = &b[b.len() - 32..];
        let word = |i: usize| u32::from_le_bytes([footer[i], footer[i + 1], footer[i + 2], footer[i + 3]]);
        // The size counts the items and the footer; the header is extra, and bit 31 says it is there.
        let size = word(12) as usize + if word(20) >> 31 == 1 { 32 } else { 0 };
        b = &b[..b.len().saturating_sub(size.max(32))];
    }
    if is_info_frame(b) {
        let (len, _) = frame(b).expect("an info frame is a frame");
        b = b.get(len..).unwrap_or_default();
    }
    b
}
