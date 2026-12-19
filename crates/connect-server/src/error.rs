//! One error type for the store, the policy layer and the HTTP API.

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Also used when the caller may not know whether the object exists.
    #[error("not found")]
    NotFound,
    #[error("authentication required")]
    Unauthorized,
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Invalid(String),
    #[error("too many attempts, try again later")]
    RateLimited,
    /// A short enrollment code from another network than the node's.
    #[error(
        "this short code works only on the network the node is on: enter the full code the \
         node shows, or add the node with an enrollment key"
    )]
    DifferentNetwork,
    /// An enrollment code that already added its node to another account.
    #[error(
        "this code was already used to add its node to an account; if that was not you, reset \
         the node's identity and enroll it again"
    )]
    CodeUsed,
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("{0}")]
    Internal(String),
}

impl Error {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::Invalid(message.into())
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::Forbidden(message.into())
    }

    pub fn internal(error: impl std::fmt::Display) -> Self {
        Self::Internal(error.to_string())
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Maps a UNIQUE violation to [`Error::Conflict`].
pub(crate) fn conflict_on_unique(error: rusqlite::Error, message: &str) -> Error {
    match &error {
        rusqlite::Error::SqliteFailure(failure, _)
            if failure.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
                || failure.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY =>
        {
            Error::Conflict(message.to_owned())
        }
        _ => Error::Db(error),
    }
}
