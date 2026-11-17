//! Counting what a manifest holds: how many games have usable rules, how
//! many only registry keys, and which paths our rule syntax refuses, and
//! why. The numbers show where our syntax and the manifest's differ.

use std::collections::BTreeMap;

use super::{GameEntry, LudusaviManifest};

/// How many example paths each refusal reason keeps.
const EXAMPLES_PER_REASON: usize = 5;

/// What a manifest holds. Games here are entries that are not aliases.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stats {
    /// Entries in the file, aliases included.
    pub entries: usize,
    pub aliases: usize,
    pub games: usize,

    /// Games with at least one file path (usable or refused).
    pub with_files: usize,
    /// Games with at least one path that became a rule.
    pub with_usable_files: usize,
    /// Games whose every file path was refused (and that have some).
    pub only_refused_files: usize,
    pub with_registry: usize,
    /// Games with registry keys and no file paths at all.
    pub registry_only: usize,
    /// Games with no file path and no registry key.
    pub nothing_to_back_up: usize,

    /// Games with at least one Steam app id.
    pub with_steam_id: usize,
    /// Different Steam app ids, extra ones included.
    pub steam_ids: usize,
    /// Steam app ids listed by more than one game.
    pub shared_steam_ids: usize,
    pub with_gog_id: usize,

    pub file_paths: usize,
    pub usable_rules: usize,
    pub refused_rules: usize,
    pub registry_keys: usize,

    /// Usable rules by folder placeholder (`base`, `winAppData`...).
    pub rules_by_placeholder: BTreeMap<&'static str, usize>,
    /// Usable rules that use `<storeUserId>`. We fill it with the real
    /// account ids; ludusavi puts `*` there.
    pub rules_with_store_user_id: usize,
    /// Usable rules with `[`, `]`, `{` or `}`. We read them as plain
    /// characters; ludusavi's glob reads `[...]` as a character class.
    /// Either way they rarely match: most are notes like `[profile name]`.
    pub rules_with_brackets: usize,

    /// Refused paths grouped by reason, the largest group first.
    pub refusals: Vec<RefusalGroup>,
}

/// Refused paths that share a reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusalGroup {
    pub reason: &'static str,
    pub count: usize,
    /// The first few paths, in the order of game names.
    pub examples: Vec<String>,
}

impl Stats {
    pub(super) fn of(manifest: &LudusaviManifest) -> Stats {
        let mut stats = Stats {
            entries: manifest.len(),
            steam_ids: manifest.by_steam_id.len(),
            shared_steam_ids: manifest
                .by_steam_id
                .values()
                .filter(|names| names.len() > 1)
                .count(),
            ..Stats::default()
        };
        let mut refusals: BTreeMap<&'static str, RefusalGroup> = BTreeMap::new();
        for game in manifest.games() {
            if game.alias_of.is_some() {
                stats.aliases += 1;
                continue;
            }
            stats.count_game(game);
            for refused in &game.refused {
                let group = refusals
                    .entry(refused.error.reason)
                    .or_insert_with(|| RefusalGroup {
                        reason: refused.error.reason,
                        count: 0,
                        examples: Vec::new(),
                    });
                group.count += 1;
                if group.examples.len() < EXAMPLES_PER_REASON {
                    group.examples.push(refused.text.clone());
                }
            }
        }
        stats.refusals = refusals.into_values().collect();
        stats
            .refusals
            .sort_by(|a, b| b.count.cmp(&a.count).then(a.reason.cmp(b.reason)));
        stats
    }

    fn count_game(&mut self, game: &GameEntry) {
        self.games += 1;
        let has_files = !(game.files.is_empty() && game.refused.is_empty());
        let has_registry = !game.registry.is_empty();
        self.with_files += usize::from(has_files);
        self.with_usable_files += usize::from(!game.files.is_empty());
        self.only_refused_files += usize::from(game.files.is_empty() && has_files);
        self.with_registry += usize::from(has_registry);
        self.registry_only += usize::from(has_registry && !has_files);
        self.nothing_to_back_up += usize::from(!game.has_any_rules());
        self.with_steam_id += usize::from(!game.steam_ids.is_empty());
        self.with_gog_id += usize::from(!game.gog_ids.is_empty());

        self.file_paths += game.files.len() + game.refused.len();
        self.usable_rules += game.files.len();
        self.refused_rules += game.refused.len();
        self.registry_keys += game.registry.len();
        for file in &game.files {
            let text = file.rule.as_str();
            *self
                .rules_by_placeholder
                .entry(file.rule.anchor().name())
                .or_default() += 1;
            self.rules_with_store_user_id += usize::from(text.contains("<storeUserId>"));
            self.rules_with_brackets += usize::from(text.contains(['[', ']', '{', '}']));
        }
    }
}
