//! Hostile playlists through the real parser and cache (the red team's
//! cases of 22.11.2026, about 65 inputs): no request leaves the pinned
//! hosts, no file lands outside the cache, and every playlist the daemon
//! writes names only the entry's own files.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

use asobia_net::{Fetch, HttpsUrl, NetError};

use super::media::tests::{BASE, HOSTS, master, mp4_box};
use super::media::{Caps, MEDIA_FOLDER, MediaCache};

#[derive(Default)]
struct Cdn {
    files: Mutex<BTreeMap<String, Vec<u8>>>,
    asked: Mutex<Vec<String>>,
}
impl Cdn {
    fn put(&self, path: &str, body: impl Into<Vec<u8>>) {
        self.files
            .lock()
            .unwrap()
            .insert(format!("{BASE}/{path}"), body.into());
    }
}
impl Fetch for Cdn {
    fn get(&self, url: &HttpsUrl, max: u64) -> Result<Vec<u8>, NetError> {
        self.asked.lock().unwrap().push(url.as_str().to_owned());
        let body = self.files.lock().unwrap().get(url.as_str()).cloned();
        match body {
            Some(b) if b.len() as u64 > max => Err(NetError::TooLarge),
            Some(b) => Ok(b),
            // Anything not planted: a generic piece (an init piece for a
            // `.mp4` name), so downloads go through.
            None if url.path().ends_with(".mp4") => Ok(super::media::mp4::make::init_of(b"avc1")),
            None => Ok(mp4_box(b"styp", 32)),
        }
    }
}

const MASTER_OK: &str = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Default\",DEFAULT=YES,URI=\"a.m3u8\"\n#EXT-X-STREAM-INF:BANDWIDTH=1000,RESOLUTION=640x360,AUDIO=\"audio\"\nv.m3u8\n";

fn media_with(seg: &str) -> String {
    format!("#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXTINF:3,\n{seg}\n#EXT-X-ENDLIST\n")
}

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out)
            } else {
                out.push(p)
            }
        }
    }
}

/// Runs one download and checks the invariants. Ok(true) on success.
fn run(master_body: &str, video: &str, audio: &str) -> Result<bool, String> {
    let dir = tempfile::tempdir().unwrap();
    let cdn = Cdn::default();
    cdn.put("hls_264_master.m3u8?t=1", master_body);
    cdn.put("v.m3u8", video);
    cdn.put("a.m3u8", audio);
    let cache = MediaCache::new(dir.path(), Caps::default());
    let res = cache.download(&cdn, 10, &master(), HOSTS);
    for u in cdn.asked.lock().unwrap().iter() {
        let host = &u[8..8 + u[8..].find('/').unwrap()];
        if !HOSTS.iter().any(|h| h.eq_ignore_ascii_case(host)) {
            return Err(format!("request off the pins: {u}"));
        }
    }
    let mut files = Vec::new();
    walk(dir.path(), &mut files);
    let root = dir.path().join(MEDIA_FOLDER[0]).join(MEDIA_FOLDER[1]);
    for f in &files {
        if !f.starts_with(&root) {
            return Err(format!("file outside the cache: {}", f.display()));
        }
    }
    if let Ok(path) = res {
        let folder = path.parent().unwrap().to_path_buf();
        let names: Vec<String> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        for f in &files {
            if f.extension().is_some_and(|e| e == "m3u8") {
                let text = std::fs::read_to_string(f).unwrap();
                for line in text.lines() {
                    if line.contains('\r') || line.contains('\0') {
                        return Err(format!("control char in {line:?}"));
                    }
                    let refs: Vec<&str> = if line.starts_with('#') {
                        line.split("URI=\"")
                            .skip(1)
                            .map(|r| r.split('"').next().unwrap())
                            .collect()
                    } else {
                        vec![line]
                    };
                    for r in refs {
                        if !names.iter().any(|n| n == r) {
                            return Err(format!("local playlist names {r:?}\n{text}"));
                        }
                    }
                }
            }
        }
        return Ok(true);
    }
    Ok(false)
}

#[test]
fn hostile_segment_references() {
    let refs = [
        "../../../../x.m4s",
        "%2e%2e/%2e%2e/x.m4s",
        "..%2f..%2fx.m4s",
        "a%5c..%5cb.m4s",
        "a\\b.m4s",
        "\\\\evil\\share\\x.mp4",
        "//evil.test/x",
        "///evil.test/x",
        "https://evil.test/x",
        "https:/\\evil.test/x",
        "https:evil.test/x",
        "HTTPS://VIDEO.AKAMAI.STEAMSTATIC.COM/x.m4s",
        "https://video.akamai.steamstatic.com./x",
        "https://video.akamai.steamstatic.com@evil.test/x",
        "https://evil.test\\@video.akamai.steamstatic.com/x",
        "https://video.akamai.steamstatic.com:443/x",
        "https://video.akamai.steamstatic.com%2f@evil.test/x",
        "https://video.akamai.steamstatic.com?@evil.test/x",
        "https://video.akamai.steamstatic.com#@evil.test/x",
        "https://video.fastly.steamstatic.com/x.m4s",
        "file:///C:/Windows/win.ini",
        "C:\\Windows\\win.ini",
        "C:/Windows/win.ini",
        "\\\\?\\C:\\x",
        "\\\\.\\pipe\\x",
        "x.m4s?q=../../a",
        "x.m4s#frag",
        "?x",
        "x.m4s\0y",
        "x.m4s\ry",
        "x.m4s y",
        "x\u{202e}.m4s",
        "data:video/mp4;base64,AAAA",
        "/",
        "/x.m4s",
        "//",
        "x/./y.m4s",
        "x//y.m4s",
        ".",
        "..",
        "...",
        "....//x",
        "x.m4s/..",
        "x.m4s/.",
        "%00",
        "%0d%0a#EXT-X-KEY:URI=x",
    ];
    let mut long = String::from("a/");
    long.push_str(&"b".repeat(5000));
    let mut ok = Vec::new();
    for r in refs.iter().map(|s| s.to_string()).chain([long]) {
        let cases = [
            (MASTER_OK.to_owned(), media_with(&r), media_with("ok.m4s")),
            (
                MASTER_OK.replace("v.m3u8\n", &format!("{r}\n")),
                media_with("ok.m4s"),
                media_with("ok.m4s"),
            ),
            (
                MASTER_OK.to_owned(),
                format!(
                    "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXT-X-MAP:URI=\"{r}\"\n#EXTINF:3,\nok.m4s\n#EXT-X-ENDLIST\n"
                ),
                media_with("ok.m4s"),
            ),
        ];
        for (m, v, a) in cases {
            match run(&m, &v, &a) {
                Err(e) => panic!("{r:?}: {e}"),
                Ok(true) => ok.push(r.chars().take(60).collect::<String>()),
                Ok(false) => {}
            }
        }
    }
    ok.dedup();
    eprintln!("accepted refs: {ok:?}");
}

#[test]
fn hostile_tags_and_shapes() {
    let crlf = media_with("ok.m4s").replace('\n', "\r\n");
    let cases: Vec<(&str, String, String)> = vec![
        ("crlf", MASTER_OK.replace('\n', "\r\n"), crlf),
        ("disc/pdt/after-end", MASTER_OK.into(), "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXT-X-DISCONTINUITY\n#EXT-X-PROGRAM-DATE-TIME:2020\n#EXTINF:3,\nok.m4s\n#EXT-X-DISCONTINUITY\n#EXTINF:3,\nok2.m4s\n#EXT-X-ENDLIST\n#EXTINF:3,\nafter-end.m4s\n".into()),
        ("dup target", MASTER_OK.into(), "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXT-X-TARGETDURATION:4294967295\n#EXTINF:3,\nok.m4s\n#EXT-X-ENDLIST\n".into()),
        ("extinf title", MASTER_OK.into(), "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXTINF:3,title\"\nok.m4s\n#EXT-X-ENDLIST\n".into()),
        ("map dup attrs", MASTER_OK.into(), "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXT-X-MAP:URI=\"ok.mp4\",URI=\"https://evil.test/x\"\n#EXTINF:3,\nok.m4s\n#EXT-X-ENDLIST\n".into()),
        ("map unterminated", MASTER_OK.into(), "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXT-X-MAP:URI=\"ok.mp4\n#EXTINF:3,\nok.m4s\n#EXT-X-ENDLIST\n".into()),
        ("lowercase key", MASTER_OK.into(), "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#ext-x-key:METHOD=AES-128,URI=\"k\"\n#EXTINF:3,\nok.m4s\n#EXT-X-ENDLIST\n".into()),
        ("variant is master", MASTER_OK.replace("v.m3u8", "hls_264_master.m3u8?t=1"), String::new()),
        ("segment is master", MASTER_OK.into(), media_with("hls_264_master.m3u8?t=1")),
        ("audio is video", MASTER_OK.replace("URI=\"a.m3u8\"", "URI=\"v.m3u8\""), media_with("ok.m4s")),
        ("codecs injection", MASTER_OK.replace("RESOLUTION=640x360", "RESOLUTION=640x360,CODECS=\"a\"\nfile:///x\""), media_with("ok.m4s")),
        ("resolution junk", MASTER_OK.replace("640x360", "640x360\n../x"), media_with("ok.m4s")),
        ("bandwidth huge", MASTER_OK.replace("BANDWIDTH=1000", "BANDWIDTH=18446744073709551615"), media_with("ok.m4s")),
        ("dur 0.", MASTER_OK.into(), "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXTINF:0.,\nok.m4s\n#EXT-X-ENDLIST\n".into()),
        ("dur .5", MASTER_OK.into(), "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXTINF:.5,\nok.m4s\n#EXT-X-ENDLIST\n".into()),
        ("bom", format!("\u{feff}{MASTER_OK}"), media_with("ok.m4s")),
        ("nul line", MASTER_OK.into(), "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXTINF:3,\n\0\n#EXT-X-ENDLIST\n".into()),
        ("group mismatch", MASTER_OK.replace("AUDIO=\"audio\"", "AUDIO=\"nope\""), media_with("ok.m4s")),
    ];
    for (name, m, v) in cases {
        let r = run(&m, &v, &media_with("ok.m4s"));
        eprintln!("{name}: {r:?}");
        assert!(r.is_ok(), "{name}: {r:?}");
    }
}

/// 600 pieces in each of two tracks: the trailer cap holds, nothing left behind.
#[test]
fn piece_count_times_size() {
    let dir = tempfile::tempdir().unwrap();
    let cdn = Cdn::default();
    cdn.put("hls_264_master.m3u8?t=1", MASTER_OK);
    let many: String = (0..600)
        .map(|i| format!("#EXTINF:3,\ns{i}.m4s\n"))
        .collect();
    let body = format!("#EXTM3U\n#EXT-X-TARGETDURATION:3\n{many}#EXT-X-ENDLIST\n");
    cdn.put("v.m3u8", body.clone());
    cdn.put("a.m3u8", body.replace("\ns", "\nt"));
    for i in 0..600 {
        cdn.put(&format!("s{i}.m4s"), mp4_box(b"styp", 140 * 1024));
        cdn.put(&format!("t{i}.m4s"), mp4_box(b"styp", 140 * 1024));
    }
    // No page asks about this download, so the default patience (20 s) applies; writing
    // 168 MB while other tests run in parallel can take longer, and the download then
    // ended `Abandoned` instead of `TooLarge`. This test is about the size cap only.
    let caps = Caps {
        abandon_after: std::time::Duration::from_secs(3600),
        ..Caps::default()
    };
    let cache = MediaCache::new(dir.path(), caps);
    let r = cache.download(&cdn, 10, &master(), HOSTS);
    eprintln!(
        "600x2x140KiB: {r:?}, requests {}",
        cdn.asked.lock().unwrap().len()
    );
    assert_eq!(r, Err(super::media::MediaError::TooLarge));
    let mut files = Vec::new();
    walk(dir.path(), &mut files);
    assert!(files.is_empty(), "{files:?}");
}
