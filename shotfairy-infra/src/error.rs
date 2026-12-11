use std::path::PathBuf;

use shotfairy_core::CoreError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum InfraError {
    #[error(transparent)]
    Core(#[from] CoreError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    InvalidData(String),
    #[error("{message} ({})", path.display())]
    FileNotFound { message: String, path: PathBuf },
    #[error("{0}")]
    InvalidOperation(String),
    #[error("{0}")]
    Render(String),
}

pub type InfraResult<T> = Result<T, InfraError>;
