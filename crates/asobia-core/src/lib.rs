//! Ядро Asobia.
//!
//! Правила, на которых держится структура:
//!
//! - ядро не знает про Tauri, WebView и JSON-команды;
//! - внешние источники (Steam) и ручные записи приводятся к одной модели [`model::Game`];
//! - файлы чужих клиентов только читаются;
//! - ничего в путях игр не удаляется без предварительного снимка.

pub mod error;
pub mod model;

pub use error::{CoreError, Result};
pub use model::{Game, GameId, Source, SourceId};
