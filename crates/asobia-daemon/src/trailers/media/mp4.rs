//! What the daemon checks inside a downloaded piece before the window may
//! open it: only enough ISO BMFF (fragmented MP4) to tell a real piece from
//! anything else.
//!
//! - Every piece starts with a box of its kind ([`PIECE_BOXES`]; an init
//!   piece [`INIT_BOXES`]), so no piece can be a playlist FFmpeg would
//!   follow (red team, 22.11.2026).
//! - An init piece names only the codecs the window plays: H.264 video
//!   (`avc1`, `avc3`) and AAC audio (`mp4a`), read from the sample
//!   descriptions (`moov/trak/mdia/minf/stbl/stsd`). Anything else, an
//!   encrypted track (`encv`, `enca`) included, is refused, so the window's
//!   FFmpeg never meets a decoder it was not meant to (red team M5).

/// The first box an init piece may start with.
pub(super) const INIT_BOXES: [&[u8; 4]; 2] = [b"ftyp", b"moov"];

/// The first box a media piece may start with.
pub(super) const PIECE_BOXES: [&[u8; 4]; 5] = [b"styp", b"moof", b"sidx", b"emsg", b"prft"];

/// The codecs of a video track's sample descriptions.
pub(super) const VIDEO_CODECS: [&[u8; 4]; 2] = [b"avc1", b"avc3"];

/// The codecs of an audio track's sample descriptions.
pub(super) const AUDIO_CODECS: [&[u8; 4]; 1] = [b"mp4a"];

/// The longest init piece read for its codecs (Steam's are about 1 KB).
pub(super) const MAX_INIT_BYTES: u64 = 1024 * 1024;

/// `head` starts with an ISO BMFF box header of one of `types`: a size of
/// at least 8 (or 1: a 64-bit size follows), then the type.
pub(super) fn starts_with_box(head: &[u8], types: &[&[u8; 4]]) -> bool {
    let (Some(size), Some(kind)) = (head.get(..4), head.get(4..8)) else {
        return false;
    };
    let size = u32::from_be_bytes([size[0], size[1], size[2], size[3]]);
    (size == 1 || size >= 8) && types.iter().any(|t| t.as_slice() == kind)
}

/// Walks the boxes of a piece as its bytes arrive and says whether they end exactly where a
/// box ends: a piece cut short (a connection that closed early, a disk that took less) stops
/// inside a box, or in the middle of a box header, and is not whole. A cut exactly between
/// two boxes cannot be told from a complete piece (a real fragment is a `moof` and a big
/// `mdat`, so a cut lands inside the `mdat` all but always).
#[derive(Debug, Default)]
pub(super) struct BoxWalk {
    /// The bytes of a box header read so far.
    header: Vec<u8>,
    /// Bytes of the current box's body still to come.
    left: u64,
    /// The boxes seen, whole or begun.
    seen: u32,
    /// A box that says it goes to the end of the file: whatever follows is its body.
    open_ended: bool,
    /// A box header that cannot be one (a size under its own header).
    bad: bool,
    /// A `moof` came and its `mdat` (the fragment's data) has not begun: a piece that stops
    /// here has the description of its samples and none of them.
    moof_open: bool,
}

impl BoxWalk {
    pub(super) fn feed(&mut self, mut data: &[u8]) {
        while !data.is_empty() && !self.bad && !self.open_ended {
            if self.left > 0 {
                let n = data
                    .len()
                    .min(usize::try_from(self.left).unwrap_or(usize::MAX));
                self.left -= n as u64;
                data = &data[n..];
                continue;
            }
            let need = if self.header.starts_with(&[0, 0, 0, 1]) {
                16
            } else {
                8
            };
            let take = data.len().min(need - self.header.len());
            self.header.extend_from_slice(&data[..take]);
            data = &data[take..];
            self.header_read();
        }
    }

    /// A header that is complete (8 bytes, or 16 for a 64-bit size) sets what comes next.
    fn header_read(&mut self) {
        let Some(size) = self.header.get(..4) else {
            return;
        };
        let size = u32::from_be_bytes([size[0], size[1], size[2], size[3]]);
        match self.header.get(4..8) {
            Some(b"moof") => self.moof_open = true,
            Some(b"mdat") => self.moof_open = false,
            _ => {}
        }
        let (header_len, total) = match size {
            1 => {
                let Some(big) = self.header.get(8..16) else {
                    return;
                };
                let mut bytes = [0u8; 8];
                bytes.copy_from_slice(big);
                (16u64, u64::from_be_bytes(bytes))
            }
            n => {
                if self.header.len() < 8 {
                    return;
                }
                (8, u64::from(n))
            }
        };
        self.header.clear();
        self.seen = self.seen.saturating_add(1);
        if size == 0 {
            self.open_ended = true;
        } else if total < header_len {
            self.bad = true;
        } else {
            self.left = total - header_len;
        }
    }

    /// The bytes fed ended at the end of a box (and there was at least one), and no `moof`
    /// is left without the `mdat` that holds its data.
    pub(super) fn is_whole(&self) -> bool {
        !self.bad
            && !self.moof_open
            && self.seen > 0
            && (self.open_ended || (self.header.is_empty() && self.left == 0))
    }
}

/// The boxes of `data`, one after the other: (type, body). A box that does
/// not fit is the end (`None` from the caller's view: malformed).
fn boxes(mut data: &[u8]) -> Option<Vec<([u8; 4], &[u8])>> {
    let mut out = Vec::new();
    while !data.is_empty() {
        let size = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as u64;
        let kind: [u8; 4] = data.get(4..8)?.try_into().ok()?;
        let (header, size) = match size {
            1 => (16u64, u64::from_be_bytes(data.get(8..16)?.try_into().ok()?)),
            0 => (8, data.len() as u64),
            n => (8, n),
        };
        if size < header || size > data.len() as u64 {
            return None;
        }
        out.push((kind, data.get(header as usize..size as usize)?));
        data = data.get(size as usize..)?;
    }
    Some(out)
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data)?
        .into_iter()
        .find(|(k, _)| k == kind)
        .map(|(_, body)| body)
}

/// The codecs of every track of an init piece (the types of the entries of
/// each `stsd`); `None` when it has no track or is malformed.
pub(super) fn init_codecs(init: &[u8]) -> Option<Vec<[u8; 4]>> {
    let moov = child(init, b"moov")?;
    let mut codecs = Vec::new();
    for (kind, trak) in boxes(moov)? {
        if &kind != b"trak" {
            continue;
        }
        let stbl = child(child(child(trak, b"mdia")?, b"minf")?, b"stbl")?;
        // A full box: version and flags (4 bytes), the entry count (4), the entries.
        let stsd = child(stbl, b"stsd")?;
        let entries = boxes(stsd.get(8..)?)?;
        if entries.is_empty() {
            return None;
        }
        codecs.extend(entries.into_iter().map(|(k, _)| k));
    }
    (!codecs.is_empty()).then_some(codecs)
}

/// An init piece of only `allowed` codecs.
pub(super) fn init_plays(init: &[u8], allowed: &[&[u8; 4]]) -> bool {
    init_codecs(init).is_some_and(|codecs| {
        codecs
            .iter()
            .all(|c| allowed.iter().any(|a| a.as_slice() == c))
    })
}

/// Test pieces: boxes and init pieces made by hand.
#[cfg(test)]
pub(crate) mod make {
    /// A box of `kind` around `body`.
    pub(crate) fn mp4_box_of(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    /// An init piece: `ftyp`, then a `moov` with one track whose sample
    /// description is `codec`.
    pub(crate) fn init_of(codec: &[u8; 4]) -> Vec<u8> {
        let entry = mp4_box_of(codec, &[0; 16]);
        let mut stsd_body = vec![0, 0, 0, 0, 0, 0, 0, 1];
        stsd_body.extend(entry);
        let stsd = mp4_box_of(b"stsd", &stsd_body);
        let stbl = mp4_box_of(b"stbl", &stsd);
        let minf = mp4_box_of(b"minf", &stbl);
        let mdia = mp4_box_of(b"mdia", &[mp4_box_of(b"mdhd", &[0; 24]), minf].concat());
        let trak = mp4_box_of(b"trak", &[mp4_box_of(b"tkhd", &[0; 84]), mdia].concat());
        let moov = mp4_box_of(b"moov", &[mp4_box_of(b"mvhd", &[0; 100]), trak].concat());
        [mp4_box_of(b"ftyp", b"iso5\0\0\x02\0iso6mp41"), moov].concat()
    }
}

#[cfg(test)]
mod tests {
    use super::make::*;
    use super::*;

    #[test]
    fn an_init_piece_of_h264_or_aac_plays_and_nothing_else_does() {
        assert!(init_plays(&init_of(b"avc1"), &VIDEO_CODECS));
        assert!(init_plays(&init_of(b"avc3"), &VIDEO_CODECS));
        assert!(init_plays(&init_of(b"mp4a"), &AUDIO_CODECS));
        for other in [b"hvc1", b"av01", b"encv", b"vp09", b"mp4a"] {
            assert!(!init_plays(&init_of(other), &VIDEO_CODECS), "{other:?}");
        }
        assert!(!init_plays(&init_of(b"enca"), &AUDIO_CODECS));
        // No track, a size that runs past the end, nothing at all.
        assert!(!init_plays(&mp4_box_of(b"ftyp", b"iso5"), &VIDEO_CODECS));
        let mut cut = init_of(b"avc1");
        cut.truncate(cut.len() - 10);
        assert!(!init_plays(&cut, &VIDEO_CODECS));
        assert!(!init_plays(b"", &VIDEO_CODECS));
        assert!(!init_plays(b"#EXTM3U\n", &VIDEO_CODECS));
    }

    #[test]
    fn a_piece_starts_with_a_box_of_its_kind() {
        assert!(starts_with_box(&mp4_box_of(b"moof", &[]), &PIECE_BOXES));
        assert!(starts_with_box(
            &[0, 0, 0, 1, b's', b'i', b'd', b'x'],
            &PIECE_BOXES
        ));
        assert!(!starts_with_box(&mp4_box_of(b"ftyp", &[]), &PIECE_BOXES));
        assert!(!starts_with_box(b"#EXTM3U\n", &PIECE_BOXES));
        assert!(!starts_with_box(
            &[0, 0, 0, 4, b'm', b'o', b'o', b'f'],
            &PIECE_BOXES
        ));
    }

    #[test]
    fn a_piece_that_is_cut_inside_a_box_is_not_whole() {
        let whole = [
            mp4_box_of(b"styp", b"msdh"),
            mp4_box_of(b"moof", &[1; 40]),
            mp4_box_of(b"mdat", &[2; 300]),
        ]
        .concat();
        let walk = |bytes: &[u8], step: usize| {
            let mut w = BoxWalk::default();
            for chunk in bytes.chunks(step) {
                w.feed(chunk);
            }
            w.is_whole()
        };
        // Fed in any piece sizes, the whole is whole.
        for step in [1, 3, 7, 64, 1000] {
            assert!(walk(&whole, step), "step {step}");
        }
        // Cut anywhere but at a box end: not whole.
        // (After the `moof` alone the data is missing: not an end.)
        let ends = [12usize, 12 + 48 + 308];
        for cut in 1..whole.len() {
            assert_eq!(walk(&whole[..cut], 5), ends.contains(&cut), "cut {cut}");
        }
        // A `moof` whose `mdat` is missing, or has begun and is cut, is not whole.
        let moof = mp4_box_of(b"moof", &[1; 40]);
        assert!(!walk(&moof, 5));
        assert!(!walk(
            &[moof.clone(), mp4_box_of(b"mdat", &[2; 9])[..10].to_vec()].concat(),
            5
        ));
        assert!(walk(&[moof, mp4_box_of(b"mdat", &[2; 9])].concat(), 5));
        // Nothing, a size under its own header, a 64-bit size cut and whole, a box to the end.
        assert!(!walk(b"", 1));
        assert!(!walk(&[0, 0, 0, 4, b'm', b'o', b'o', b'f'], 8));
        let mut big = vec![0, 0, 0, 1, b'm', b'd', b'a', b't'];
        big.extend_from_slice(&20u64.to_be_bytes());
        big.extend_from_slice(&[9; 4]);
        assert!(walk(&big, 3));
        assert!(!walk(&big[..big.len() - 1], 3));
        assert!(walk(&[0, 0, 0, 0, b'm', b'd', b'a', b't', 1, 2, 3], 2));
    }
}
