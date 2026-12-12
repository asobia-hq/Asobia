//! The one legendary Asobia runs: its version, where it comes from, its size and SHA-256.
//!
//! legendary is a separate open program under the GPL (`GPL-3.0-or-later`, its
//! `pyproject.toml` at the tag). Asobia runs its official release **unmodified**, as a
//! program of its own, downloads it only when the user first adds an Epic account (never
//! in Asobia's package), into Asobia's data folder, and checks the file against the values
//! below before every run. A file that differs never runs.
//!
//! The values come from the release page of the tag (the size and the SHA-256 GitHub lists
//! for each file), read on 12.12.2026 without downloading the program. Only the Windows
//! x64 program is pinned; on any other system Epic's downloads say they are not there yet
//! ([`for_this_computer`] is `None`).

/// The version of legendary.
pub const VERSION: &str = "0.21.1";

/// Its licence, as the project states it (SPDX).
pub const LICENSE: &str = "GPL-3.0-or-later";

/// The source of exactly this version.
pub const SOURCE_URL: &str = "https://github.com/legendary-gl/legendary/tree/0.21.1";

/// The release page of this version.
pub const RELEASE_URL: &str = "https://github.com/legendary-gl/legendary/releases/tag/0.21.1";

/// The host the download starts at.
pub const DOWNLOAD_HOST: &str = "github.com";

/// The one host its redirect may lead to (GitHub's host for release files).
pub const REDIRECT_HOST: &str = "release-assets.githubusercontent.com";

/// One program file of the release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub version: String,
    /// Where it is downloaded from (on [`DOWNLOAD_HOST`]).
    pub url: String,
    /// Its exact size in bytes.
    pub size: u64,
    /// Its SHA-256, 64 lowercase hex digits.
    pub sha256: String,
}

/// The Windows x64 program of [`VERSION`].
pub fn windows_x64() -> Pin {
    Pin {
        version: VERSION.to_owned(),
        url: "https://github.com/legendary-gl/legendary/releases/download/0.21.1/legendary_windows_x64.exe"
            .to_owned(),
        size: 17_654_404,
        sha256: "6be77857dc0a6dd33ea7442ce8b5291944ec6da53757f81ca95b57ce794baf5b".to_owned(),
    }
}

/// The program for a system (`std::env::consts::OS`) and processor
/// (`std::env::consts::ARCH`), if one is pinned.
pub fn for_system(os: &str, arch: &str) -> Option<Pin> {
    (os == "windows" && arch == "x86_64").then(windows_x64)
}

/// The program for this computer, if one is pinned.
pub fn for_this_computer() -> Option<Pin> {
    for_system(std::env::consts::OS, std::env::consts::ARCH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pinned_program_is_a_whole_sha256_on_the_download_host() {
        let pin = windows_x64();
        assert_eq!(pin.sha256.len(), 64);
        assert!(
            pin.sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        assert!(pin.url.starts_with(&format!(
            "https://{DOWNLOAD_HOST}/legendary-gl/legendary/releases/download/{VERSION}/"
        )));
        assert!(SOURCE_URL.ends_with(VERSION) && RELEASE_URL.ends_with(VERSION));
        assert!(pin.size > 1024 * 1024);
    }

    #[test]
    fn only_windows_x64_is_pinned() {
        assert!(for_system("windows", "x86_64").is_some());
        assert!(for_system("windows", "aarch64").is_none());
        assert!(for_system("linux", "x86_64").is_none());
        assert!(for_system("macos", "aarch64").is_none());
    }
}
