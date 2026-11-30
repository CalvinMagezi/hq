use thiserror::Error;

/// What can go wrong. No variant carries a name, a path, a SQL text or a message from the OS or
/// SQLite: those can quote what was being read. A folder or file that cannot be read is not an
/// error: it is counted in the report, which then says it is not complete.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    #[error("the name to search for is empty")]
    EmptyName,
    #[error(
        "the name to search for is shorter than {} characters",
        crate::needle::MIN_NAME_CHARS
    )]
    NameTooShort,
    #[error(
        "the name to search for is longer than {} bytes",
        crate::needle::MAX_NAME_BYTES
    )]
    NameTooLong,
    #[error("no customer with that id is in the books")]
    UnknownCustomer,
    #[error("the typed name does not match the customer's name in the books")]
    NameMismatch,
    #[error("the customer notes could not be read; nothing was changed")]
    BooksUnreadable,
    #[error("removing the customer from the books failed part way; run it again")]
    BooksFailed,
    #[error("the database could not be opened read only (sqlite code {0})")]
    Database(i32),
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Database(match e {
            rusqlite::Error::SqliteFailure(f, _) => f.extended_code,
            _ => -1,
        })
    }
}

pub type Result<T> = std::result::Result<T, Error>;
