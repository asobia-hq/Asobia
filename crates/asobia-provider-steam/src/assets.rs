//! Pictures Steam already keeps on disk: `appcache/librarycache/<appid>/`.
//!
//! Older clients put the files right there; newer ones also use one
//! level of subfolders named by a hash. Names we know:
//!
//! | File | Kind |
//! |---|---|
//! | `library_600x900.jpg`, `library_capsule.jpg` | cover (`_2x`: double size) |
//! | `library_hero.jpg` | hero |
//! | `logo.png` | logo |
//! | `header.jpg`, `library_header.jpg` | header |
//! | `<40 hex digits>.jpg` | icon |
//!
//! A `_<language>` suffix (`library_600x900_russian.jpg`) marks a localized
//! picture; all variants are returned and the window picks one.
//! `library_hero_blur.jpg` (blurred by Steam) is left out on purpose: the
//! window blurs live.

use std::collections::BTreeSet;

use asobia_api::{AssetKind, DirEntry, EntryKind, HostApi, HostError, HostPath, LocalAsset};

use crate::issues::Issues;
use crate::limits::{MAX_ASSET_ENTRIES, MAX_DIR_ENTRIES};
use crate::numbers::parse_id;

pub(crate) const LIBRARY_CACHE_DIR: &str = "appcache/librarycache";

/// App ids that have a folder in the library cache. One listing for the
/// whole scan instead of one failed lookup per game.
pub(crate) fn cached_app_ids(
    host: &dyn HostApi,
    steam: &HostPath,
    issues: &mut Issues,
) -> BTreeSet<u32> {
    match host.list_dir(&steam.join(LIBRARY_CACHE_DIR), MAX_DIR_ENTRIES) {
        Ok(entries) => entries
            .iter()
            // Folders only: a link here could lead anywhere (a network
            // share, a pipe), and Steam makes none.
            .filter(|e| e.kind == EntryKind::Dir)
            .filter_map(|e| parse_id(&e.name))
            .collect(),
        Err(HostError::NotFound) => BTreeSet::new(),
        Err(error) => {
            issues.host(error, LIBRARY_CACHE_DIR);
            BTreeSet::new()
        }
    }
}

/// The pictures of one app, sorted by path.
pub(crate) fn local_assets(
    host: &dyn HostApi,
    steam: &HostPath,
    appid: u32,
    issues: &mut Issues,
) -> Vec<LocalAsset> {
    let dir = steam.join(&format!("{LIBRARY_CACHE_DIR}/{appid}"));
    let subject = format!("{LIBRARY_CACHE_DIR}/{appid}");
    let Some(entries) = list(host, &dir, issues, &subject) else {
        return Vec::new();
    };
    let mut out = assets_in(&dir, &entries);
    for sub in entries.iter().filter(|e| e.kind == EntryKind::Dir) {
        let sub_dir = dir.join(&sub.name);
        if let Some(sub_entries) = list(host, &sub_dir, issues, &subject) {
            out.extend(assets_in(&sub_dir, &sub_entries));
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn list(
    host: &dyn HostApi,
    dir: &HostPath,
    issues: &mut Issues,
    subject: &str,
) -> Option<Vec<DirEntry>> {
    match host.list_dir(dir, MAX_ASSET_ENTRIES) {
        Ok(entries) => Some(entries),
        Err(HostError::NotFound) => None,
        Err(error) => {
            issues.host(error, subject);
            None
        }
    }
}

fn assets_in(dir: &HostPath, entries: &[DirEntry]) -> Vec<LocalAsset> {
    entries
        .iter()
        .filter(|e| e.kind == EntryKind::File)
        .filter_map(|e| {
            let (kind, language, high_res) = classify(&e.name)?;
            Some(LocalAsset {
                kind,
                language,
                high_res,
                path: dir.join(&e.name),
            })
        })
        .collect()
}

/// What a file name means: kind, language, double size.
fn classify(file_name: &str) -> Option<(AssetKind, Option<String>, bool)> {
    let (stem, ext) = file_name.rsplit_once('.')?;
    if !matches!(ext.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png") {
        return None;
    }
    // Without this, `blur` would read as a language of the hero.
    if stem.starts_with("library_hero_blur") {
        return None;
    }
    if stem.len() == 40 && stem.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some((AssetKind::Icon, None, false));
    }
    let (stem, high_res) = match stem.strip_suffix("_2x") {
        Some(rest) => (rest, true),
        None => (stem, false),
    };
    if let Some(kind) = base_kind(stem) {
        return Some((kind, None, high_res));
    }
    let (base, language) = stem.rsplit_once('_')?;
    if language.is_empty() || !language.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    Some((base_kind(base)?, Some(language.to_owned()), high_res))
}

fn base_kind(stem: &str) -> Option<AssetKind> {
    Some(match stem {
        "library_600x900" | "library_capsule" => AssetKind::Cover,
        "library_hero" => AssetKind::Hero,
        "logo" => AssetKind::Logo,
        // The second name is the newer one, beside `library_capsule`.
        "header" | "library_header" => AssetKind::Header,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_classified() {
        let c = |n: &str| classify(n);
        assert_eq!(
            c("library_600x900.jpg"),
            Some((AssetKind::Cover, None, false))
        );
        assert_eq!(
            c("library_600x900_2x.jpg"),
            Some((AssetKind::Cover, None, true))
        );
        assert_eq!(
            c("library_600x900_russian.jpg"),
            Some((AssetKind::Cover, Some("russian".into()), false))
        );
        assert_eq!(
            c("logo_schinese.png"),
            Some((AssetKind::Logo, Some("schinese".into()), false))
        );
        assert_eq!(c("library_hero.jpg"), Some((AssetKind::Hero, None, false)));
        assert_eq!(c("header.jpg"), Some((AssetKind::Header, None, false)));
        assert_eq!(
            c("library_header.jpg"),
            Some((AssetKind::Header, None, false))
        );
        assert_eq!(
            c("library_header_russian.jpg"),
            Some((AssetKind::Header, Some("russian".into()), false))
        );
        assert_eq!(
            c("6b0312cda02f5f777efa2f3318c307ff9acafbb5.jpg"),
            Some((AssetKind::Icon, None, false))
        );
        for skipped in [
            "library_hero_blur.jpg",
            "logo.txt",
            "random.jpg",
            "logo_X.png",
            "logo_.png",
            "noext",
        ] {
            assert_eq!(c(skipped), None, "{skipped}");
        }
    }
}
