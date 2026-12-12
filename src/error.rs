use std::path::PathBuf;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, TesseraError>;

#[derive(Debug, Error)]
pub enum TesseraError {
    #[error("{0}")]
    Validation(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("policy refused: {0}")]
    Policy(String),

    #[error("lock error: {0}")]
    Lock(String),

    #[error("git error: {0}")]
    Git(String),

    #[error("yaml error in {path}: {message}")]
    Yaml { path: PathBuf, message: String },

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("sqlite error: {0}")]
    Sql(#[from] rusqlite::Error),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

pub fn validation(message: impl Into<String>) -> TesseraError {
    TesseraError::Validation(message.into())
}
