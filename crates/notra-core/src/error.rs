use thiserror::Error;

pub type Result<T> = std::result::Result<T, NotraError>;

#[derive(Debug, Error)]
pub enum NotraError {
    #[error("Entity not found: {entity} ({id})")]
    NotFound { entity: &'static str, id: String },

    #[error("Invalid input: {0}")]
    InvalidInput(String),

    #[error("Validation error: {0}")]
    Validation(String),

    #[error("Page is locked and cannot be edited: {0}")]
    PageLocked(String),

    #[error("Storage error: {0}")]
    Storage(String),

    #[error("Sync error: {0}")]
    Sync(String),

    #[error("Offline: remote sync transport is unavailable or offline mode is enabled")]
    Offline,

    #[error("Formula error: {0}")]
    Formula(String),

    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("Conflict error: {0}")]
    Conflict(String),

    #[error("Internal error: {0}")]
    Internal(String),
}
