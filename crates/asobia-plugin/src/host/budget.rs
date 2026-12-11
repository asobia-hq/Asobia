//! A plugin's answer is measured before it is read into its type.
//!
//! The line limit bounds the text, not what the text becomes: a million
//! tiny entries (`{"root":"a"}`) fit in a few megabytes and would become a
//! million structures of a hundred bytes each. So the answer is walked
//! once without keeping anything (no tree, no strings), counting every
//! array element and object member and the length of every string, and is
//! refused before any typed reading when it goes over a budget. The
//! budget is far above what a real scan needs (a library of a few hundred
//! games is a few thousand values; the provider's own caps, 20 000 copies
//! that cannot be reached and 256 accounts, stay under it).

use std::cell::Cell;
use std::fmt;

use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};

/// The most copies one scan may hold: the Steam provider's own caps, 20 000
/// copies from libraries that cannot be reached (`MAX_UNAVAILABLE_COPIES`),
/// with installed and played ones on top.
pub const MAX_COPIES: usize = 30_000;
/// Values one copy may take: a bare one (a library not plugged in) is
/// about 17; a copy with its pictures, its Steam Cloud switch and a few
/// entries a few dozen. The provider caps the rest (accounts 256, issues
/// 256, cloud entries 64 a copy).
pub const VALUES_PER_COPY: usize = 40;
/// Every array element and object member of one answer, together:
/// sized from the provider's own caps, with headroom, so a scan at those
/// caps always fits (1 200 000).
pub const MAX_VALUES: usize = MAX_COPIES * VALUES_PER_COPY;
/// The elements of one array: the longest list a provider sends is its
/// copies.
pub const MAX_ARRAY: usize = 100_000;
/// The bytes of one string (a path, a name).
pub const MAX_STRING: usize = 64 * 1024;

/// Whether `json` stays within the budget (and is JSON at all).
pub(super) fn fits(json: &str) -> bool {
    let left = Cell::new(MAX_VALUES);
    let mut reader = serde_json::Deserializer::from_str(json);
    Count { left: &left }.deserialize(&mut reader).is_ok() && reader.end().is_ok()
}

#[derive(Clone, Copy)]
struct Count<'b> {
    left: &'b Cell<usize>,
}

impl Count<'_> {
    fn spend<E: de::Error>(&self) -> Result<(), E> {
        match self.left.get().checked_sub(1) {
            Some(left) => {
                self.left.set(left);
                Ok(())
            }
            None => Err(E::custom("over the budget")),
        }
    }
}

impl<'de> DeserializeSeed<'de> for Count<'_> {
    type Value = ();

    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Count<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_none<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<(), E> {
        if text.len() > MAX_STRING {
            return Err(E::custom("a string over the budget"));
        }
        Ok(())
    }

    fn visit_borrowed_str<E: de::Error>(self, text: &'de str) -> Result<(), E> {
        self.visit_str(text)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let mut n = 0usize;
        while seq.next_element_seed(self)?.is_some() {
            n += 1;
            if n > MAX_ARRAY {
                return Err(de::Error::custom("an array over the budget"));
            }
            self.spend()?;
        }
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while map.next_key_seed(self)?.is_some() {
            map.next_value_seed(self)?;
            self.spend()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scan at the Steam provider's own caps: 20 000 copies from libraries
    /// that cannot be reached (each with all of appinfo's art), 256 accounts,
    /// 256 issues. It must fit.
    #[test]
    fn a_scan_at_the_providers_caps_fits() {
        use asobia_api::{
            Account, AccountId, AppKind, CloudInfo, CopyFlags, CopyRecord, ExternalId, HealthState,
            InstallState, Issue, IssueKind, LogoPin, LogoPosition, ProviderHealth, SaveRoots,
            ScanReport, StoreArt,
        };
        let copies = (0..20_000u32)
            .map(|i| CopyRecord {
                external_id: ExternalId(format!("{}", 100_000 + i)),
                account: None,
                title: Some(format!("Game {i}")),
                kind: AppKind::Game,
                install: InstallState::Unavailable,
                save_roots: SaveRoots {
                    root: Some(asobia_api::HostPath::new(r"C:\Program Files (x86)\Steam")),
                    base: None,
                    store_game_id: Some(format!("{}", 100_000 + i)),
                },
                local_assets: Vec::new(),
                remote_assets: Vec::new(),
                store_page: None,
                // Every name appinfo may give, at the provider's own length cap (128 bytes).
                store_art: Some(StoreArt {
                    cover: Some("c".repeat(128)),
                    hero: Some("h".repeat(128)),
                    logo: Some("l".repeat(128)),
                    icon: Some("i".repeat(128)),
                    client_icon: Some("k".repeat(128)),
                    logo_position: Some(LogoPosition {
                        pin: LogoPin::BottomCenter,
                        width_pct: Some(1000),
                        height_pct: Some(1000),
                    }),
                }),
                cloud: CloudInfo {
                    store_cloud: Some(true),
                    ..CloudInfo::default()
                },
                flags: CopyFlags::default(),
            })
            .collect();
        let accounts = (0..256u32)
            .map(|i| Account {
                id: AccountId(format!("{}", 1000 + i)),
                display_name: Some(format!("Player {i}")),
                most_recent: i == 0,
                has_local_data: true,
                in_login_list: Some(true),
                avatar: None,
                store_user_ids: Vec::new(),
            })
            .collect();
        let issues = (0..256)
            .map(|i| {
                Issue::new(
                    IssueKind::Missing,
                    format!("library 2: steamapps/appmanifest_{i}.acf"),
                )
            })
            .collect();
        let report = ScanReport {
            copies,
            accounts,
            store_user_ids: Vec::new(),
            accounts_left_out: Vec::new(),
            health: ProviderHealth {
                state: HealthState::Degraded,
                issues,
            },
            incomplete: false,
        };
        let json = serde_json::to_string(&report).unwrap_or_default();
        assert!(
            json.len() < crate::host::MAX_PLUGIN_LINE,
            "{} bytes",
            json.len()
        );
        assert!(fits(&json), "a scan at the provider's caps must fit");
    }

    #[test]
    fn a_real_answer_fits_and_a_swarm_of_tiny_values_does_not() {
        assert!(fits(
            r#"{"copies":[{"external_id":"10","title":"Ten"}],"health":{"state":"ok","issues":[]}}"#
        ));
        let swarm = format!("[{}]", vec![r#"{"root":"a"}"#; MAX_ARRAY + 1].join(","));
        assert!(!fits(&swarm));
        let wide = format!(
            "[{}]",
            vec![format!("[{}]", vec!["0"; 90_000].join(",")); 14].join(",")
        );
        assert!(!fits(&wide), "the whole answer has a budget too");
        let long = format!("{{\"title\":\"{}\"}}", "x".repeat(MAX_STRING + 1));
        assert!(!fits(&long));
        let escaped = format!("{{\"title\":\"{}\"}}", "\\u0041".repeat(1000));
        assert!(fits(&escaped));
        assert!(!fits("not json"));
        assert!(!fits("{} trailing"));
    }
}
