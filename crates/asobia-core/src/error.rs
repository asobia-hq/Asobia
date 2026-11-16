use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("игра не найдена: {0}")]
    GameNotFound(String),

    #[error("источник не поддерживает операцию: {0}")]
    UnsupportedSource(&'static str),

    #[error("игра уже запущена: {0}")]
    AlreadyRunning(String),

    #[error("игра не запущена: {0}")]
    NotRunning(String),

    #[error("снимок не найден: {0}")]
    SnapshotNotFound(String),

    #[error("снимок повреждён, нет метаданных: {0}")]
    SnapshotDamaged(String),

    #[error("ошибка ввода-вывода: {path}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("ошибка базы: {0}")]
    Store(#[from] sqlx::Error),
}

pub type Result<T> = std::result::Result<T, CoreError>;
