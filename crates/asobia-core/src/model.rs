//! Единая модель игры.
//!
//! Внутри лаунчера источник игры не виден, поэтому модель одна для всех источников.
//! Источник нужен только там, где поведение действительно разное: сканирование, запуск,
//! future-поля вроде мультиаккаунта.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Типизированный идентификатор записи в нашей базе.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GameId(pub String);

impl GameId {
    pub fn new() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }
}

impl Default for GameId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::ops::Deref for GameId {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

/// Идентификатор игры у источника. Для Steam это appid.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SourceId(pub String);

impl std::ops::Deref for SourceId {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Steam,
    Manual,
}

impl Source {
    /// Источник, файлы которого нельзя менять.
    pub fn is_read_only(&self) -> bool {
        matches!(self, Source::Steam)
    }
}

/// Игра в библиотеке.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Game {
    pub id: GameId,
    pub source: Source,
    pub source_id: Option<SourceId>,
    pub title: String,
    /// exe известен не всегда: у Steam-игры его может не быть до первого запуска.
    pub exe: Option<PathBuf>,
    pub work_dir: Option<PathBuf>,
    pub args: Vec<String>,
    /// Корень сейвов, заданный вручную. Манифест ludusavi дополняет его, но не заменяет.
    pub save_root: Option<PathBuf>,
    pub added_at: i64,
    pub last_played_at: Option<i64>,
    pub playtime_s: u64,
}

impl Game {
    pub fn new_manual(title: impl Into<String>, exe: PathBuf, added_at: i64) -> Self {
        Self {
            id: GameId::new(),
            source: Source::Manual,
            source_id: None,
            title: title.into(),
            exe: Some(exe),
            work_dir: None,
            args: Vec::new(),
            save_root: None,
            added_at,
            last_played_at: None,
            playtime_s: 0,
        }
    }

    pub fn from_steam(appid: impl Into<String>, title: impl Into<String>, added_at: i64) -> Self {
        let appid = appid.into();
        Self {
            id: GameId::new(),
            source: Source::Steam,
            source_id: Some(SourceId(appid)),
            title: title.into(),
            exe: None,
            work_dir: None,
            args: Vec::new(),
            save_root: None,
            added_at,
            last_played_at: None,
            playtime_s: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_game_keeps_exe() {
        let game = Game::new_manual("Тест", PathBuf::from(r"D:\games\test.exe"), 1);
        assert_eq!(game.source, Source::Manual);
        assert_eq!(game.exe.as_deref(), Some(std::path::Path::new(r"D:\games\test.exe")));
        assert!(game.source_id.is_none());
    }

    #[test]
    fn steam_game_has_no_exe_until_launch() {
        let game = Game::from_steam("730", "Counter-Strike 2", 1);
        assert_eq!(game.source_id.as_deref(), Some("730"));
        assert!(game.exe.is_none());
        assert!(game.source.is_read_only());
    }

    #[test]
    fn ids_are_unique() {
        assert_ne!(GameId::new(), GameId::new());
    }
}
