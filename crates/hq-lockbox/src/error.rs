//! What can go wrong, in words that can be shown to the owner or a model. None carries a value.

pub type Result<T> = std::result::Result<T, LockboxError>;

#[derive(Debug, thiserror::Error)]
pub enum LockboxError {
    #[error("there is no Lockbox on this machine")]
    NotHere,
    #[error("nothing called {0:?} is in the Lockbox")]
    NotFound(String),
    #[error("{0:?} is already in the Lockbox")]
    Exists(String),
    #[error(
        "the Lockbox is shut (Stop everything shuts it). The owner opens it again in Settings, Lockbox"
    )]
    Frozen,
    #[error("the owner has {0:?} switched off")]
    Off(String),
    #[error("{who} has no permission to use {item:?}")]
    NotAllowed { who: String, item: String },
    #[error("{item:?} may not be sent to {to}")]
    WrongPlace { item: String, to: String },
    #[error("this machine's Lockbox key is not available: {0}")]
    NoKey(String),
    #[error(
        "{0:?} could not be opened: the file was changed, or it was sealed for another machine"
    )]
    Broken(String),
    #[error("{0}")]
    Invalid(String),
    #[error("the Lockbox folder: {0}")]
    Io(#[from] std::io::Error),
}
