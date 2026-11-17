//! Counting what a manifest holds: how many games have usable rules, how
//! many only registry keys, and which paths and games were refused, and
//! why. The numbers show where our syntax and the manifest's differ.

use std::collections::BTreeMap;

use super::{FileRule, GameEntry, GameProblem, LudusaviManifest, Os};

/// How many examples each group keeps.
const EXAMPLES_PER_GROUP: usize = 5;

/// What a manifest holds. "Games" are entries that are not aliases.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stats {
    /// Entries read, aliases included.
    pub entries: usize,
    pub aliases: usize,
    pub games: usize,
    /// Games left out because a value did not fit the schema.
    pub refused_games: usize,

    /// Games with at least one file path (usable or refused).
    pub with_files: usize,
    /// Games with at least one path that became a rule.
    pub with_usable_rules: usize,
    /// Games without a single usable rule: registry only, refused paths
    /// only, or nothing listed.
    pub without_usable_rules: usize,
    /// Games whose every file path was refused (and that have some).
    pub only_refused_files: usize,
    pub with_registry: usize,
    /// Games with registry keys and no file paths at all.
    pub registry_only: usize,
    /// Games for which the manifest lists no place at all.
    pub nothing_listed: usize,

    /// Games with at least one Steam app id.
    pub with_steam_id: usize,
    /// Different Steam app ids, extra ones included.
    pub steam_ids: usize,
    /// Steam app ids listed by more than one game.
    pub shared_steam_ids: usize,
    pub with_gog_id: usize,

    /// File paths, usable and refused (registry keys listed under `files`
    /// not included).
    pub file_paths: usize,
    pub usable_rules: usize,
    pub refused_paths: usize,
    /// All registry keys, those listed under `files` included.
    pub registry_keys: usize,
    pub registry_keys_under_files: usize,

    /// Usable rules by folder placeholder (`base`, `winAppData`...).
    pub rules_by_placeholder: BTreeMap<&'static str, usize>,
    /// Usable rules that use `<storeUserId>`. We fill it with the real
    /// account ids; ludusavi puts `*` there.
    pub rules_with_store_user_id: usize,
    /// Usable rules with `[`, `]`, `{` or `}`. We read them as plain
    /// characters; ludusavi's glob reads `[...]` as a character class.
    /// Either way they rarely match: most are notes like `[profile name]`.
    pub rules_with_brackets: usize,
    /// Usable rules that are never scanned on Windows: every condition
    /// names another operating system.
    pub rules_not_for_windows: usize,

    /// Refused paths grouped by reason, the largest group first.
    pub refusals: Vec<RefusalGroup>,
    /// Refused games grouped by problem, the largest group first.
    pub game_problems: Vec<GameProblemGroup>,
}

/// Refused paths that share a reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusalGroup {
    pub reason: &'static str,
    pub count: usize,
    /// The first few paths, in the order of game names.
    pub examples: Vec<String>,
}

/// Refused games that share a problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameProblemGroup {
    pub problem: GameProblem,
    pub count: usize,
    /// The first few game names, in file order.
    pub examples: Vec<String>,
}

impl Stats {
    pub(super) fn of(manifest: &LudusaviManifest) -> Stats {
        let mut stats = Stats {
            entries: manifest.len(),
            refused_games: manifest.refused_games().len(),
            steam_ids: manifest.by_steam_id.len(),
            shared_steam_ids: manifest
                .by_steam_id
                .values()
                .filter(|positions| positions.len() > 1)
                .count(),
            ..Stats::default()
        };
        let mut refusals = Groups::default();
        for game in manifest.entries() {
            if game.alias_of.is_some() {
                stats.aliases += 1;
                continue;
            }
            stats.count_game(game);
            for refused in &game.refused_files {
                refusals.add(refused.error.reason, &refused.text);
            }
        }
        let mut problems = Groups::default();
        for refused in manifest.refused_games() {
            problems.add(refused.problem, &refused.name);
        }
        stats.refusals = refusals
            .sorted()
            .map(|(reason, count, examples)| RefusalGroup {
                reason,
                count,
                examples,
            })
            .collect();
        stats.game_problems = problems
            .sorted()
            .map(|(problem, count, examples)| GameProblemGroup {
                problem,
                count,
                examples,
            })
            .collect();
        stats
    }

    fn count_game(&mut self, game: &GameEntry) {
        self.games += 1;
        let has_files = !(game.files.is_empty() && game.refused_files.is_empty());
        let has_registry = !game.registry.is_empty();
        self.with_files += usize::from(has_files);
        self.with_usable_rules += usize::from(game.has_usable_rules());
        self.without_usable_rules += usize::from(!game.has_usable_rules());
        self.only_refused_files += usize::from(has_files && !game.has_usable_rules());
        self.with_registry += usize::from(has_registry);
        // Counted on its own: such a game "has rules", yet nothing of it can
        // be backed up until registry support exists. The plan's question
        // "how many games are registry only" is answered by this number.
        self.registry_only += usize::from(has_registry && !has_files);
        self.nothing_listed += usize::from(!game.lists_any_location());
        self.with_steam_id += usize::from(!game.steam_ids.is_empty());
        self.with_gog_id += usize::from(!game.gog_ids.is_empty());

        self.file_paths += game.files.len() + game.refused_files.len();
        self.usable_rules += game.files.len();
        self.refused_paths += game.refused_files.len();
        self.registry_keys += game.registry.len();
        self.registry_keys_under_files += game
            .registry
            .iter()
            .filter(|key| key.listed_under_files)
            .count();
        for file in &game.files {
            let text = file.rule.as_str();
            *self
                .rules_by_placeholder
                .entry(file.rule.anchor().name())
                .or_default() += 1;
            self.rules_with_store_user_id += usize::from(text.contains("<storeUserId>"));
            self.rules_with_brackets += usize::from(text.contains(['[', ']', '{', '}']));
            self.rules_not_for_windows += usize::from(!may_apply_on_windows(file));
        }
    }
}

/// True when some condition allows Windows, for some store.
fn may_apply_on_windows(file: &FileRule) -> bool {
    file.when.is_empty()
        || file
            .when
            .iter()
            .any(|c| matches!(c.os, None | Some(Os::Windows)))
}

/// Counts by key, keeping the first few examples of each.
struct Groups<K> {
    by_key: BTreeMap<K, (usize, Vec<String>)>,
}

impl<K> Default for Groups<K> {
    fn default() -> Self {
        Groups {
            by_key: BTreeMap::new(),
        }
    }
}

impl<K: Ord + Copy> Groups<K> {
    fn add(&mut self, key: K, example: &str) {
        let (count, examples) = self.by_key.entry(key).or_default();
        *count += 1;
        if examples.len() < EXAMPLES_PER_GROUP {
            examples.push(example.to_owned());
        }
    }

    /// The groups, the largest first; equal sizes in key order.
    fn sorted(self) -> impl Iterator<Item = (K, usize, Vec<String>)> {
        let mut groups: Vec<_> = self
            .by_key
            .into_iter()
            .map(|(key, (count, examples))| (key, count, examples))
            .collect();
        groups.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        groups.into_iter()
    }
}
