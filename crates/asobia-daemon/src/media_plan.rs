//! Which picture of each kind a game shows, where it may come from and in what order, and
//! how the daemon downloads the kinds that come by address: one table, [`PLAN`].
//!
//! ```text
//! a game's live copies (installed ones first)
//!   -> for each kind (cover, header, hero, logo, icon): its sources in order,
//!        the first that has a picture now wins            (Library: the listing, the page)
//!   -> for the kinds a store publishes at an address: the rank, the pin, the half-cache rule
//!                                                          (StoreMedia: what is asked first,
//!                                                           what the cache's trim keeps)
//! ```
//!
//! The table only says the order. Each source keeps its own rules: a copy's file must be a
//! plain local file now (`library::picture_of`), a download must be in the cache already
//! (`StoreMedia::picture`, never the network), a store page's logo is never waited for
//! (`EpicStore::logo`). The cache policy the download part sets is written in
//! `docs/spec/store-media.md`.

use asobia_api::AssetKind;

/// Where a game's picture of one kind may come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A file a store client keeps on disk for one of the game's copies
    /// (`CopyRecord::local_assets`): Steam's `librarycache`, a program's own icon.
    CopyFile,
    /// A picture one of the game's copies names at an address (`CopyRecord::remote_assets`),
    /// once the daemon has downloaded it under the copy's provider (`StoreMedia::picture`).
    CopyDownload,
    /// The logo on the Epic store page of the game's Epic copy, for a game with no Steam
    /// copy, when the page is in the cache (`EpicStore::logo`).
    EpicStorePage,
    /// A picture a daemon owner holds for the game (`StoreMedia::queued_picture`: Steam's
    /// CDN, found by the daemon, not by a plugin), once it is downloaded.
    DaemonDownload,
}

/// What the cache's trim does with a downloaded picture of one kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pin {
    /// Never taken by the trim: the set the library's list shows.
    Always,
    /// Kept while it fits beside the pictures pinned always (those still to come counted at
    /// the largest a picture may be), in the order of the ranks; the others can make room.
    WhileFits,
}

/// How the pictures of one kind are downloaded, when a store publishes them at an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Download {
    /// The order of a pass: a lower rank is asked for first. One URL named as two kinds is
    /// the kind of the lower rank.
    pub rank: u8,
    pub pin: Pin,
    /// Still downloaded when the pass's set fills half the cache or more. Past all of the
    /// cache nothing is.
    pub past_half_cache: bool,
}

/// One kind's row of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindPlan {
    pub kind: AssetKind,
    /// In order: the first that has a picture now wins.
    pub sources: &'static [Source],
    /// `None`: a picture of this kind at an address is never downloaded.
    pub download: Option<Download>,
}

const COVER: KindPlan = KindPlan {
    kind: AssetKind::Cover,
    sources: &[
        Source::CopyFile,
        Source::CopyDownload,
        Source::DaemonDownload,
    ],
    download: Some(Download {
        rank: 0,
        pin: Pin::Always,
        past_half_cache: true,
    }),
};

const HEADER: KindPlan = KindPlan {
    kind: AssetKind::Header,
    sources: &[Source::CopyFile],
    download: None,
};

const HERO: KindPlan = KindPlan {
    kind: AssetKind::Hero,
    sources: &[
        Source::CopyFile,
        Source::CopyDownload,
        Source::DaemonDownload,
    ],
    download: Some(Download {
        rank: 3,
        pin: Pin::WhileFits,
        past_half_cache: false,
    }),
};

const LOGO: KindPlan = KindPlan {
    kind: AssetKind::Logo,
    sources: &[
        Source::CopyFile,
        Source::CopyDownload,
        Source::EpicStorePage,
        Source::DaemonDownload,
    ],
    download: Some(Download {
        rank: 2,
        pin: Pin::WhileFits,
        past_half_cache: false,
    }),
};

const ICON: KindPlan = KindPlan {
    kind: AssetKind::Icon,
    sources: &[
        Source::CopyFile,
        Source::CopyDownload,
        Source::DaemonDownload,
    ],
    download: Some(Download {
        rank: 1,
        pin: Pin::Always,
        past_half_cache: true,
    }),
};

/// The table: every kind once.
pub const PLAN: [&KindPlan; 5] = [&COVER, &HEADER, &HERO, &LOGO, &ICON];

/// The row of `kind`.
pub fn plan_of(kind: AssetKind) -> &'static KindPlan {
    match kind {
        AssetKind::Cover => &COVER,
        AssetKind::Header => &HEADER,
        AssetKind::Hero => &HERO,
        AssetKind::Logo => &LOGO,
        AssetKind::Icon => &ICON,
    }
}

/// How pictures of `kind` are downloaded; `None` when they are not.
pub fn download_of(kind: AssetKind) -> Option<Download> {
    plan_of(kind).download
}

/// The picture of `kind` from the first of its sources that has one: `find` answers for one
/// source, and is not asked about the sources after the first that does.
pub fn choose(kind: AssetKind, mut find: impl FnMut(Source) -> Option<String>) -> Option<String> {
    plan_of(kind)
        .sources
        .iter()
        .find_map(|source| find(*source))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [AssetKind; 5] = [
        AssetKind::Cover,
        AssetKind::Header,
        AssetKind::Hero,
        AssetKind::Logo,
        AssetKind::Icon,
    ];

    /// What `choose` asked, and the answer, when `has` lists the sources that have a picture.
    fn asked(kind: AssetKind, has: &[Source]) -> (Vec<Source>, Option<String>) {
        let mut asked = Vec::new();
        let got = choose(kind, |source| {
            asked.push(source);
            has.contains(&source).then(|| format!("{source:?}"))
        });
        (asked, got)
    }

    #[test]
    fn every_kind_has_one_row_and_the_row_is_its_own() {
        for kind in KINDS {
            assert_eq!(plan_of(kind).kind, kind);
            assert_eq!(
                PLAN.iter().filter(|p| p.kind == kind).count(),
                1,
                "{kind:?}"
            );
        }
    }

    #[test]
    fn every_kind_tries_a_copys_own_file_first() {
        for plan in PLAN {
            assert_eq!(
                plan.sources.first(),
                Some(&Source::CopyFile),
                "{:?}",
                plan.kind
            );
            let mut seen = Vec::new();
            for source in plan.sources {
                assert!(
                    !seen.contains(source),
                    "{:?} names {source:?} twice",
                    plan.kind
                );
                seen.push(*source);
            }
        }
    }

    #[test]
    fn the_cover_is_a_copys_file_then_its_download_then_a_daemon_owners() {
        assert_eq!(
            COVER.sources,
            &[
                Source::CopyFile,
                Source::CopyDownload,
                Source::DaemonDownload
            ]
        );
        let (asked_, got) = asked(AssetKind::Cover, &[Source::CopyFile, Source::CopyDownload]);
        assert_eq!(asked_, [Source::CopyFile], "the first that has one ends it");
        assert_eq!(got.as_deref(), Some("CopyFile"));
        let (asked_, got) = asked(AssetKind::Cover, &[Source::CopyDownload]);
        assert_eq!(asked_, [Source::CopyFile, Source::CopyDownload]);
        assert_eq!(got.as_deref(), Some("CopyDownload"));
        assert_eq!(
            asked(AssetKind::Cover, &[Source::DaemonDownload])
                .1
                .as_deref(),
            Some("DaemonDownload"),
            "a daemon owner's picture fills a hole"
        );
        assert_eq!(asked(AssetKind::Cover, &[]).1, None);
        assert_eq!(
            asked(AssetKind::Cover, &[Source::EpicStorePage]).1,
            None,
            "a store page has no cover"
        );
    }

    #[test]
    fn the_header_is_only_a_copys_file() {
        assert_eq!(HEADER.sources, &[Source::CopyFile]);
        assert_eq!(
            asked(
                AssetKind::Header,
                &[Source::CopyDownload, Source::DaemonDownload]
            )
            .1,
            None
        );
        assert_eq!(
            asked(AssetKind::Header, &[Source::CopyFile]).1.as_deref(),
            Some("CopyFile")
        );
        assert_eq!(HEADER.download, None, "never downloaded");
    }

    #[test]
    fn the_hero_is_a_copys_file_then_its_download_then_a_daemon_owners() {
        assert_eq!(
            HERO.sources,
            &[
                Source::CopyFile,
                Source::CopyDownload,
                Source::DaemonDownload
            ]
        );
        assert_eq!(
            asked(AssetKind::Hero, &[Source::CopyDownload]).1.as_deref(),
            Some("CopyDownload")
        );
        assert_eq!(asked(AssetKind::Hero, &[Source::EpicStorePage]).1, None);
    }

    #[test]
    fn the_logo_is_a_copys_file_then_its_download_then_the_epic_page_then_a_daemon_owners() {
        assert_eq!(
            LOGO.sources,
            &[
                Source::CopyFile,
                Source::CopyDownload,
                Source::EpicStorePage,
                Source::DaemonDownload
            ]
        );
        assert_eq!(
            asked(
                AssetKind::Logo,
                &[Source::EpicStorePage, Source::DaemonDownload]
            )
            .1
            .as_deref(),
            Some("EpicStorePage"),
            "the game's own store page before a picture the daemon found"
        );
        let (asked_, got) = asked(AssetKind::Logo, &[Source::EpicStorePage]);
        assert_eq!(asked_, &LOGO.sources[..3]);
        assert_eq!(got.as_deref(), Some("EpicStorePage"));
        assert_eq!(
            asked(
                AssetKind::Logo,
                &[Source::CopyDownload, Source::EpicStorePage]
            )
            .1
            .as_deref(),
            Some("CopyDownload"),
            "a copy's picture before the store page"
        );
    }

    #[test]
    fn the_icon_is_a_copys_file_then_its_download_then_a_daemon_owners() {
        assert_eq!(
            ICON.sources,
            &[
                Source::CopyFile,
                Source::CopyDownload,
                Source::DaemonDownload
            ]
        );
        assert_eq!(
            asked(AssetKind::Icon, &[Source::CopyFile, Source::CopyDownload])
                .1
                .as_deref(),
            Some("CopyFile"),
            "a program's own icon first"
        );
        assert_eq!(asked(AssetKind::Icon, &[Source::EpicStorePage]).1, None);
    }

    #[test]
    fn icons_come_right_after_covers_and_are_always_kept() {
        let icon = download_of(AssetKind::Icon).unwrap();
        assert_eq!(icon.pin, Pin::Always, "the list shows them, as covers");
        assert!(icon.past_half_cache);
        assert_eq!(icon.rank, download_of(AssetKind::Cover).unwrap().rank + 1);
    }

    #[test]
    fn logos_come_before_heroes_are_kept_while_they_fit_and_stop_at_half_the_cache() {
        let logo = download_of(AssetKind::Logo).unwrap();
        assert_eq!(logo.pin, Pin::WhileFits);
        assert!(!logo.past_half_cache);
        assert!(logo.rank < download_of(AssetKind::Hero).unwrap().rank);
    }

    #[test]
    fn every_kind_but_the_header_is_downloaded() {
        for plan in PLAN {
            assert_eq!(
                plan.download.is_some(),
                plan.kind != AssetKind::Header,
                "{:?}",
                plan.kind
            );
        }
    }

    #[test]
    fn covers_are_downloaded_first_and_always_kept() {
        let cover = download_of(AssetKind::Cover).unwrap();
        assert_eq!(cover.pin, Pin::Always);
        assert!(cover.past_half_cache);
        for plan in PLAN {
            if let Some(download) = plan.download
                && plan.kind != AssetKind::Cover
            {
                assert!(download.rank > cover.rank, "{:?}", plan.kind);
            }
        }
    }

    #[test]
    fn heroes_come_after_covers_are_kept_while_they_fit_and_stop_at_half_the_cache() {
        let hero = download_of(AssetKind::Hero).unwrap();
        assert_eq!(hero.pin, Pin::WhileFits);
        assert!(!hero.past_half_cache);
    }

    #[test]
    fn the_ranks_are_distinct_and_a_kind_always_kept_never_waits_behind_one_that_may_go() {
        let mut downloads: Vec<(AssetKind, Download)> = PLAN
            .iter()
            .filter_map(|p| p.download.map(|d| (p.kind, d)))
            .collect();
        downloads.sort_by_key(|(_, d)| d.rank);
        for pair in downloads.windows(2) {
            assert!(pair[0].1.rank < pair[1].1.rank, "{pair:?}");
            assert!(
                !(pair[0].1.pin == Pin::WhileFits && pair[1].1.pin == Pin::Always),
                "{pair:?}"
            );
        }
        for (kind, download) in downloads {
            // A kind stopped at half the cache is one the trim may take: else a set that
            // fills half the cache could not make room for what it skips anyway.
            if !download.past_half_cache {
                assert_eq!(download.pin, Pin::WhileFits, "{kind:?}");
            }
        }
    }

    #[test]
    fn a_kind_that_is_downloaded_is_one_a_download_can_show() {
        for plan in PLAN {
            if plan.download.is_some() {
                assert!(
                    plan.sources.contains(&Source::CopyDownload)
                        && plan.sources.contains(&Source::DaemonDownload),
                    "{:?} would be downloaded and never shown",
                    plan.kind
                );
            }
        }
    }
}
