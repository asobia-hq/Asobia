//! Reading Steam's HLS playlists, and writing the local ones the window
//! plays.
//!
//! Only what a video-on-demand trailer needs is read: the master playlist's
//! variants (`EXT-X-STREAM-INF`) and audio renditions (`EXT-X-MEDIA`), and a
//! media playlist's init piece (`EXT-X-MAP`) and pieces (`EXTINF`). Every
//! other tag is left out of what is written. Refused, because a download
//! would not be the same media: encryption (`EXT-X-KEY`,
//! `EXT-X-SESSION-KEY`), byte ranges (`EXT-X-BYTERANGE`, a `BYTERANGE` on the
//! map), and a playlist without `EXT-X-ENDLIST` (a live one). URIs are
//! returned as written; the caller resolves and checks each one.
//!
//! The local playlists name only the files the daemon chose (`video.m3u8`,
//! `v-init.mp4`, `v-00001.mp4`, ...; the views of a download in progress
//! `view-<n>.m3u8`, `view-<n>-v.m3u8`, `view-<n>-a.m3u8`), relative to their
//! own folder.

/// The longest playlist read.
pub const MAX_PLAYLIST_BYTES: u64 = 256 * 1024;

/// The most pieces of one track (Steam cuts 3 s pieces: about 30 minutes).
pub const MAX_SEGMENTS: usize = 600;

/// The trailer quality asked for: the tallest picture taken.
pub use asobia_rpc::methods::library::TrailerQuality as Quality;

/// The highest bandwidth picked for a quality when a lower variant exists (bits per second).
/// Steam's H.264 variants (checked 04.12.2026): 1920 x 1080 at 5 800 000, 1280 x 720 at
/// 2 600 000, 854 x 480 at 1 400 000, 640 x 360 at 1 000 000. Each ceiling sits a little
/// above its quality's variant, so that variant fits and the one above it does not.
pub fn bandwidth_ceiling(quality: Quality) -> u64 {
    match quality {
        Quality::P480 => 1_500_000,
        Quality::P720 => 2_700_000,
        Quality::P1080 => 6_000_000,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HlsError {
    #[error("hls.malformed")]
    Malformed,
    #[error("hls.encrypted")]
    Encrypted,
    #[error("hls.byte_range")]
    ByteRange,
    #[error("hls.live")]
    Live,
    #[error("hls.too_long")]
    TooLong,
    #[error("hls.no_variant")]
    NoVariant,
}

impl HlsError {
    pub fn key(&self) -> &'static str {
        match self {
            Self::Malformed => "hls.malformed",
            Self::Encrypted => "hls.encrypted",
            Self::ByteRange => "hls.byte_range",
            Self::Live => "hls.live",
            Self::TooLong => "hls.too_long",
            Self::NoVariant => "hls.no_variant",
        }
    }
}

/// One variant of a master playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub bandwidth: u64,
    pub resolution: Option<(u32, u32)>,
    /// Only letters, digits, dots and commas (it is written back).
    pub codecs: Option<String>,
    pub audio_group: Option<String>,
    pub uri: String,
}

/// An audio rendition with a playlist of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Audio {
    pub group: String,
    pub default: bool,
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Master {
    pub variants: Vec<Variant>,
    pub audio: Vec<Audio>,
}

/// What to download: one video variant, and its audio playlist when the
/// audio is separate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub video: Variant,
    pub audio: Option<Audio>,
}

/// A media playlist: the init piece and the pieces with their durations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Media {
    pub target_duration: u32,
    pub init: Option<String>,
    /// (duration as written, checked: digits and one dot; URI).
    pub segments: Vec<(String, String)>,
}

fn text(bytes: &[u8]) -> Result<&str, HlsError> {
    let text = std::str::from_utf8(bytes).map_err(|_| HlsError::Malformed)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if !text.starts_with("#EXTM3U") {
        return Err(HlsError::Malformed);
    }
    Ok(text)
}

/// `KEY=VALUE,KEY="VALUE",...` of a tag. Quoted values keep their commas.
fn attributes(list: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = list;
    while !rest.is_empty() {
        let Some(eq) = rest.find('=') else { break };
        let key = rest[..eq].trim().to_ascii_uppercase();
        rest = &rest[eq + 1..];
        let value;
        if let Some(quoted) = rest.strip_prefix('"') {
            let end = quoted.find('"').unwrap_or(quoted.len());
            value = quoted[..end].to_owned();
            rest = quoted.get(end + 1..).unwrap_or("");
            rest = rest.strip_prefix(',').unwrap_or(rest);
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            value = rest[..end].trim().to_owned();
            rest = rest.get(end + 1..).unwrap_or("");
        }
        out.push((key, value));
    }
    out
}

fn get<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn refuse_tricks(line: &str) -> Result<(), HlsError> {
    if line.starts_with("#EXT-X-KEY") || line.starts_with("#EXT-X-SESSION-KEY") {
        return Err(HlsError::Encrypted);
    }
    if line.starts_with("#EXT-X-BYTERANGE") {
        return Err(HlsError::ByteRange);
    }
    Ok(())
}

pub fn parse_master(bytes: &[u8]) -> Result<Master, HlsError> {
    let mut master = Master {
        variants: Vec::new(),
        audio: Vec::new(),
    };
    let mut pending: Option<Variant> = None;
    for line in text(bytes)?.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        refuse_tricks(line)?;
        if let Some(list) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let attrs = attributes(list);
            let bandwidth = get(&attrs, "BANDWIDTH")
                .and_then(|b| b.parse().ok())
                .ok_or(HlsError::Malformed)?;
            let resolution = get(&attrs, "RESOLUTION").and_then(|r| {
                let (w, h) = r.split_once('x')?;
                Some((w.parse().ok()?, h.parse().ok()?))
            });
            let codecs = get(&attrs, "CODECS")
                .filter(|c| {
                    c.len() <= 64
                        && c.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b',')
                })
                .map(str::to_owned);
            pending = Some(Variant {
                bandwidth,
                resolution,
                codecs,
                audio_group: get(&attrs, "AUDIO").map(str::to_owned),
                uri: String::new(),
            });
        } else if let Some(list) = line.strip_prefix("#EXT-X-MEDIA:") {
            let attrs = attributes(list);
            if get(&attrs, "TYPE") != Some("AUDIO") {
                continue;
            }
            if let (Some(group), Some(uri)) = (get(&attrs, "GROUP-ID"), get(&attrs, "URI")) {
                master.audio.push(Audio {
                    group: group.to_owned(),
                    default: get(&attrs, "DEFAULT") == Some("YES"),
                    uri: uri.to_owned(),
                });
            }
        } else if line.starts_with('#') {
            continue;
        } else if let Some(mut variant) = pending.take() {
            variant.uri = line.to_owned();
            master.variants.push(variant);
        }
        if master.variants.len() + master.audio.len() > 64 {
            return Err(HlsError::TooLong);
        }
    }
    Ok(master)
}

/// The variant to download: of those at most [`bandwidth_ceiling`] of `quality`, the
/// tallest at most `quality`'s height (then the highest bandwidth), so a movie without the
/// quality asked for gives the nearest lower one; when none is that low, the lowest. Its
/// audio: the default rendition of its group with a playlist, else the first one.
pub fn choose(master: &Master, quality: Quality) -> Result<Choice, HlsError> {
    ranked(master, bandwidth_ceiling(quality), quality)
        .into_iter()
        .next()
        .ok_or(HlsError::NoVariant)
}

/// The variants to try, best first: [`choose`]'s pick under `max_bandwidth`
/// (at most the quality's ceiling), then every lighter one, the heaviest first.
/// A caller takes the first that fits its size and its link.
pub fn ranked(master: &Master, max_bandwidth: u64, quality: Quality) -> Vec<Choice> {
    let max_bandwidth = max_bandwidth.min(bandwidth_ceiling(quality));
    let max_height = quality.height();
    let height = |v: &Variant| v.resolution.map_or(0, |(_, h)| h);
    let best = master
        .variants
        .iter()
        .filter(|v| v.bandwidth <= max_bandwidth && height(v) <= max_height)
        .max_by_key(|v| (height(v), v.bandwidth))
        .or_else(|| master.variants.iter().min_by_key(|v| v.bandwidth));
    let Some(best) = best else {
        return Vec::new();
    };
    let mut lighter: Vec<&Variant> = master
        .variants
        .iter()
        .filter(|v| v.bandwidth < best.bandwidth)
        .collect();
    lighter.sort_by_key(|v| std::cmp::Reverse(v.bandwidth));
    std::iter::once(best)
        .chain(lighter)
        .map(|video| Choice {
            video: video.clone(),
            audio: audio_of(master, video),
        })
        .collect()
}

/// A variant's audio: the default rendition of its group with a playlist,
/// else the first one.
fn audio_of(master: &Master, video: &Variant) -> Option<Audio> {
    video.audio_group.as_ref().and_then(|group| {
        let mut of_group = master.audio.iter().filter(|a| &a.group == group);
        let first = of_group.clone().next();
        of_group.find(|a| a.default).or(first).cloned()
    })
}

pub fn parse_media(bytes: &[u8]) -> Result<Media, HlsError> {
    let mut media = Media {
        target_duration: 0,
        init: None,
        segments: Vec::new(),
    };
    let mut duration: Option<String> = None;
    let mut ended = false;
    for line in text(bytes)?.lines().map(str::trim) {
        if line.is_empty() {
            continue;
        }
        refuse_tricks(line)?;
        if line.starts_with("#EXT-X-STREAM-INF") {
            return Err(HlsError::Malformed);
        } else if let Some(n) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            media.target_duration = n.parse().map_err(|_| HlsError::Malformed)?;
        } else if let Some(list) = line.strip_prefix("#EXT-X-MAP:") {
            let attrs = attributes(list);
            if get(&attrs, "BYTERANGE").is_some() {
                return Err(HlsError::ByteRange);
            }
            if media.init.is_some() {
                // One init piece for the whole track only.
                return Err(HlsError::Malformed);
            }
            media.init = Some(get(&attrs, "URI").ok_or(HlsError::Malformed)?.to_owned());
        } else if let Some(value) = line.strip_prefix("#EXTINF:") {
            let d = value.split(',').next().unwrap_or_default().trim();
            let ok = !d.is_empty()
                && d.len() <= 10
                && d.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                && d.bytes().filter(|&b| b == b'.').count() <= 1
                && d.parse::<f64>().is_ok_and(|x| x > 0.0 && x < 3600.0);
            if !ok {
                return Err(HlsError::Malformed);
            }
            duration = Some(d.to_owned());
        } else if line == "#EXT-X-ENDLIST" {
            // The end: whatever a playlist lists after it is not read (red team
            // 22.11.2026: pieces after the end were downloaded too).
            ended = true;
            break;
        } else if line.starts_with('#') {
            continue;
        } else {
            let d = duration.take().ok_or(HlsError::Malformed)?;
            media.segments.push((d, line.to_owned()));
            if media.segments.len() > MAX_SEGMENTS {
                return Err(HlsError::TooLong);
            }
        }
    }
    if !ended {
        return Err(HlsError::Live);
    }
    if media.segments.is_empty() || media.target_duration == 0 || media.target_duration > 3600 {
        return Err(HlsError::Malformed);
    }
    Ok(media)
}

/// The local name of a track's init piece and pieces (`v` video, `a` audio).
pub fn init_name(track: char) -> String {
    format!("{track}-init.mp4")
}

pub fn segment_name(track: char, index: usize) -> String {
    format!("{track}-{:05}.mp4", index + 1)
}

/// The media playlist of a track: `video.m3u8`, `audio.m3u8`; in a view
/// (see [`view_master_name`]) `view-<n>-v.m3u8`, `view-<n>-a.m3u8`.
pub fn playlist_name(track: char, view: Option<u32>) -> String {
    match (view, track) {
        (Some(n), 'a') => format!("view-{n}-a.m3u8"),
        (Some(n), _) => format!("view-{n}-v.m3u8"),
        (None, 'a') => "audio.m3u8".to_owned(),
        (None, _) => "video.m3u8".to_owned(),
    }
}

pub const MASTER_NAME: &str = "master.m3u8";

/// The master playlist of a view: what one answer of a download still
/// running hands out (`media.rs`, "Views").
pub fn view_master_name(view: u32) -> String {
    format!("view-{view}.m3u8")
}

/// The local media playlist of a track: only the daemon's own file names,
/// relative to their folder. `ended`: the whole track (`#EXT-X-ENDLIST`, a
/// video on demand); otherwise the pieces so far, which FFmpeg reads as a
/// live stream and reads again until the end is written.
///
/// A live playlist has no `#EXT-X-PLAYLIST-TYPE`: with `EVENT`, Qt 6.12
/// takes the length at the first read and stops there, and starts no
/// earlier (`docs/spec/ipc.md`, "Online trailers").
pub fn render_media(
    track: char,
    target_duration: u32,
    has_init: bool,
    durations: &[String],
    ended: bool,
) -> String {
    render_media_from(track, target_duration, has_init, 0, durations, ended)
}

/// [`render_media`] of the pieces from `first` on (a view that starts later in the trailer,
/// 1.12): `durations` are those pieces', and they are numbered from `first`
/// (`#EXT-X-MEDIA-SEQUENCE`), so a player that reads the playlist again knows them.
pub fn render_media_from(
    track: char,
    target_duration: u32,
    has_init: bool,
    first: usize,
    durations: &[String],
    ended: bool,
) -> String {
    let mut out = String::from("#EXTM3U\n#EXT-X-VERSION:7\n");
    if ended {
        out.push_str("#EXT-X-PLAYLIST-TYPE:VOD\n");
    }
    out.push_str("#EXT-X-INDEPENDENT-SEGMENTS\n");
    out.push_str(&format!(
        "#EXT-X-TARGETDURATION:{target_duration}\n#EXT-X-MEDIA-SEQUENCE:{first}\n"
    ));
    if has_init {
        out.push_str(&format!("#EXT-X-MAP:URI=\"{}\"\n", init_name(track)));
    }
    for (i, d) in durations.iter().enumerate() {
        out.push_str(&format!(
            "#EXTINF:{d},\n{}\n",
            segment_name(track, first + i)
        ));
    }
    if ended {
        out.push_str("#EXT-X-ENDLIST\n");
    }
    out
}

/// The local master playlist: the one video variant, and the audio
/// rendition when it is separate, naming the media playlists of `view`
/// (`None`: the entry's own).
pub fn render_master(
    bandwidth: u64,
    resolution: Option<(u32, u32)>,
    codecs: Option<&str>,
    has_audio: bool,
    view: Option<u32>,
) -> String {
    let mut out = String::from("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n");
    if has_audio {
        out.push_str(&format!(
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Default\",AUTOSELECT=YES,DEFAULT=YES,URI=\"{}\"\n",
            playlist_name('a', view)
        ));
    }
    out.push_str(&format!("#EXT-X-STREAM-INF:BANDWIDTH={bandwidth}"));
    if let Some(c) = codecs {
        out.push_str(&format!(",CODECS=\"{c}\""));
    }
    if let Some((w, h)) = resolution {
        out.push_str(&format!(",RESOLUTION={w}x{h}"));
    }
    if has_audio {
        out.push_str(",AUDIO=\"audio\"");
    }
    out.push('\n');
    out.push_str(&playlist_name('v', view));
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Steam's master playlist as served on 22.11.2026 (the shape; made-up paths).
    pub(crate) const MASTER: &str = "#EXTM3U
#EXT-X-VERSION:7
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Default\",AUTOSELECT=YES,DEFAULT=YES,URI=\"hls_264_3_audio.m3u8\"
#EXT-X-STREAM-INF:BANDWIDTH=2600000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=940x528,FRAME-RATE=30,AUDIO=\"audio\"
hls_264_0_video.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=1400000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=854x480,FRAME-RATE=30,AUDIO=\"audio\"
hls_264_1_video.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=1000000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=640x360,FRAME-RATE=30,AUDIO=\"audio\"
hls_264_2_video.m3u8
";

    /// The four variants Steam served on 04.12.2026 (public appdetails, three games; made-up
    /// paths): 1080p at 5.8, 720p at 2.6, 480p at 1.4, 360p at 1.0 Mbit/s.
    const FOUR: &str = "#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Default\",AUTOSELECT=YES,DEFAULT=YES,URI=\"a.m3u8\"
#EXT-X-STREAM-INF:BANDWIDTH=5800000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=1920x1080,AUDIO=\"audio\"
v1080.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=2600000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=1280x720,AUDIO=\"audio\"
v720.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=1400000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=854x480,AUDIO=\"audio\"
v480.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=1000000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=640x360,AUDIO=\"audio\"
v360.m3u8
";

    fn picked(master: &str, quality: Quality) -> String {
        choose(&parse_master(master.as_bytes()).unwrap(), quality)
            .unwrap()
            .video
            .uri
    }

    #[test]
    fn each_quality_takes_the_tallest_variant_at_most_its_height() {
        assert_eq!(picked(FOUR, Quality::P1080), "v1080.m3u8");
        assert_eq!(picked(FOUR, Quality::P720), "v720.m3u8");
        assert_eq!(picked(FOUR, Quality::P480), "v480.m3u8");
        let master = parse_master(FOUR.as_bytes()).unwrap();
        let choice = choose(&master, Quality::P1080).unwrap();
        assert_eq!(choice.video.resolution, Some((1920, 1080)));
        assert_eq!(choice.audio.unwrap().uri, "a.m3u8");
    }

    #[test]
    fn a_missing_quality_gives_the_nearest_lower_one() {
        // No 1080p: 1080 asked, 720 taken. No 720p either: 480.
        let no_1080: String = FOUR
            .lines()
            .filter(|l| !l.contains("1920x1080") && *l != "v1080.m3u8")
            .map(|l| {
                format!(
                    "{l}
"
                )
            })
            .collect();
        assert_eq!(picked(&no_1080, Quality::P1080), "v720.m3u8");
        let only_low: String = no_1080
            .lines()
            .filter(|l| !l.contains("1280x720") && *l != "v720.m3u8")
            .map(|l| {
                format!(
                    "{l}
"
                )
            })
            .collect();
        assert_eq!(picked(&only_low, Quality::P1080), "v480.m3u8");
        assert_eq!(picked(&only_low, Quality::P720), "v480.m3u8");
        // Nothing as low as asked: the lightest.
        assert_eq!(picked(&only_low, Quality::P480), "v480.m3u8");
        let tall = "#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=5800000,RESOLUTION=1920x1080
only.m3u8
";
        assert_eq!(picked(tall, Quality::P480), "only.m3u8");
    }

    #[test]
    fn lighter_variants_come_next_and_a_slow_link_starts_lower() {
        let master = parse_master(FOUR.as_bytes()).unwrap();
        let bandwidths = |max, quality| {
            ranked(&master, max, quality)
                .iter()
                .map(|c| c.video.bandwidth)
                .collect::<Vec<_>>()
        };
        let top = bandwidth_ceiling(Quality::P1080);
        assert_eq!(
            bandwidths(top, Quality::P1080),
            [5_800_000, 2_600_000, 1_400_000, 1_000_000]
        );
        assert_eq!(
            bandwidths(bandwidth_ceiling(Quality::P720), Quality::P720),
            [2_600_000, 1_400_000, 1_000_000]
        );
        // The ceiling of a quality is never passed, whatever the link could carry.
        assert_eq!(bandwidths(u64::MAX, Quality::P480), [1_400_000, 1_000_000]);
        // The slow-link rule (four fifths of the last rate) still lowers the pick.
        assert_eq!(
            bandwidths(3_000_000, Quality::P1080),
            [2_600_000, 1_400_000, 1_000_000]
        );
        assert_eq!(
            bandwidths(1_500_000, Quality::P1080),
            [1_400_000, 1_000_000]
        );
        // Slower than the lightest: the lightest still.
        assert_eq!(bandwidths(10, Quality::P1080), [1_000_000]);
        assert!(ranked(&master, 10, Quality::P720)[0].audio.is_some());
    }

    #[test]
    fn the_ceilings_fit_steams_variants_of_their_quality_only() {
        for (quality, bandwidth, next) in [
            (Quality::P480, 1_400_000, 2_600_000),
            (Quality::P720, 2_600_000, 5_800_000),
            (Quality::P1080, 5_800_000, u64::MAX),
        ] {
            assert!(bandwidth_ceiling(quality) >= bandwidth, "{quality:?}");
            assert!(bandwidth_ceiling(quality) < next, "{quality:?}");
        }
    }

    #[test]
    fn the_old_shape_of_steams_master_still_gives_its_528p_variant_and_its_audio() {
        let choice = choose(&parse_master(MASTER.as_bytes()).unwrap(), Quality::P720).unwrap();
        assert_eq!(choice.video.uri, "hls_264_0_video.m3u8");
        assert_eq!(choice.video.resolution, Some((940, 528)));
        assert_eq!(
            choice.video.codecs.as_deref(),
            Some("avc1.640029,mp4a.40.2")
        );
        assert_eq!(choice.audio.unwrap().uri, "hls_264_3_audio.m3u8");
    }

    #[test]
    fn a_tall_or_heavy_variant_gives_way_to_a_lighter_one() {
        let master = "#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=9000000,RESOLUTION=3840x2160
uhd.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1280x720
hd.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=2400000,RESOLUTION=1920x1080
fhd-cheap.m3u8
";
        let q = Quality::P720;
        let choice = choose(&parse_master(master.as_bytes()).unwrap(), q).unwrap();
        assert_eq!(choice.video.uri, "hd.m3u8");
        assert!(choice.audio.is_none());
        // 1080 asked: the cheap 1080p, never the 2160p.
        assert_eq!(picked(master, Quality::P1080), "fhd-cheap.m3u8");
        // Only heavy ones: the lightest.
        let heavy = "#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=9000000
a.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=8000000
b.m3u8
";
        assert_eq!(picked(heavy, q), "b.m3u8");
        assert_eq!(
            choose(
                &parse_master(
                    b"#EXTM3U
"
                )
                .unwrap(),
                q
            )
            .unwrap_err(),
            HlsError::NoVariant
        );
    }

    const MEDIA: &str = "#EXTM3U
#EXT-X-VERSION:7
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-TARGETDURATION:3
#EXT-X-MEDIA-SEQUENCE:0
#EXT-X-MAP:URI=\"dash_h264/init-stream0.m4s\"
#EXTINF:3
dash_h264/chunk-stream0-00001.m4s
#EXTINF:3,
dash_h264/chunk-stream0-00002.m4s
#EXTINF:1.6
dash_h264/chunk-stream0-00003.m4s
#EXT-X-ENDLIST
";

    #[test]
    fn steams_media_playlist_reads() {
        let media = parse_media(MEDIA.as_bytes()).unwrap();
        assert_eq!(media.target_duration, 3);
        assert_eq!(media.init.as_deref(), Some("dash_h264/init-stream0.m4s"));
        assert_eq!(media.segments.len(), 3);
        assert_eq!(media.segments[2].0, "1.6");
    }

    #[test]
    fn keys_byte_ranges_and_live_playlists_are_refused() {
        let with = |line: &str| MEDIA.replace("#EXT-X-MEDIA-SEQUENCE:0", line);
        assert_eq!(
            parse_media(with("#EXT-X-KEY:METHOD=AES-128,URI=\"https://x/k\"").as_bytes()),
            Err(HlsError::Encrypted)
        );
        assert_eq!(
            parse_media(with("#EXT-X-BYTERANGE:100@0").as_bytes()),
            Err(HlsError::ByteRange)
        );
        assert_eq!(
            parse_media(
                MEDIA
                    .replace(
                        "init-stream0.m4s\"",
                        "init-stream0.m4s\",BYTERANGE=\"100@0\""
                    )
                    .as_bytes()
            ),
            Err(HlsError::ByteRange)
        );
        assert_eq!(
            parse_media(MEDIA.replace("#EXT-X-ENDLIST\n", "").as_bytes()),
            Err(HlsError::Live)
        );
        assert_eq!(
            parse_master(format!("{MASTER}#EXT-X-SESSION-KEY:METHOD=AES-128\n").as_bytes()),
            Err(HlsError::Encrypted)
        );
        for bad_duration in ["-3", "1e9", "3.0.0", "", "99999"] {
            let text = MEDIA.replace("#EXTINF:1.6", &format!("#EXTINF:{bad_duration}"));
            assert_eq!(
                parse_media(text.as_bytes()),
                Err(HlsError::Malformed),
                "{bad_duration:?}"
            );
        }
        let many: String = (0..=MAX_SEGMENTS)
            .map(|i| format!("#EXTINF:3\ns{i}.m4s\n"))
            .collect();
        let long = format!("#EXTM3U\n#EXT-X-TARGETDURATION:3\n{many}#EXT-X-ENDLIST\n");
        assert_eq!(parse_media(long.as_bytes()), Err(HlsError::TooLong));
        assert_eq!(parse_media(b"not a playlist"), Err(HlsError::Malformed));
    }

    #[test]
    fn local_playlists_name_only_local_files() {
        let media = render_media('v', 3, true, &["3".into(), "1.6".into()], true);
        assert_eq!(
            media,
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-INDEPENDENT-SEGMENTS\n\
             #EXT-X-TARGETDURATION:3\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-MAP:URI=\"v-init.mp4\"\n\
             #EXTINF:3,\nv-00001.mp4\n#EXTINF:1.6,\nv-00002.mp4\n#EXT-X-ENDLIST\n"
        );
        let master = render_master(2_600_000, Some((940, 528)), Some("avc1.640029"), true, None);
        assert!(master.contains("URI=\"audio.m3u8\""));
        assert!(master.ends_with("AUDIO=\"audio\"\nvideo.m3u8\n"));
        assert!(!master.contains("http") && !media.contains("http"));
    }

    #[test]
    fn a_track_still_downloading_is_a_live_playlist_without_a_type() {
        let live = render_media('a', 3, true, &["3".into()], false);
        assert_eq!(
            live,
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n\
             #EXT-X-TARGETDURATION:3\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-MAP:URI=\"a-init.mp4\"\n\
             #EXTINF:3,\na-00001.mp4\n"
        );
        assert!(!live.contains("ENDLIST") && !live.contains("PLAYLIST-TYPE"));
        let view = render_master(1000, None, None, true, Some(7));
        assert!(view.contains("URI=\"view-7-a.m3u8\""));
        assert!(view.ends_with("\nview-7-v.m3u8\n"));
        assert_eq!(view_master_name(7), "view-7.m3u8");
    }

    #[test]
    fn pieces_after_the_end_are_not_read() {
        let after = MEDIA.replace(
            "#EXT-X-ENDLIST\n",
            "#EXT-X-ENDLIST\n#EXTINF:3\nafter-the-end.m4s\n#EXT-X-KEY:METHOD=AES-128\n",
        );
        let media = parse_media(after.as_bytes()).unwrap();
        assert_eq!(media.segments.len(), 3);
        assert!(media.segments.iter().all(|(_, u)| !u.contains("after")));
    }
}
