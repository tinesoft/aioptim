use std::fmt;

/// Anything that can go wrong in the core.
#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Database(rusqlite::Error),
    /// A price table that isn't in models.dev's format.
    Prices(String),
    /// `config.toml` can't be changed.
    Config(String),
    /// This file has changed since the fix or the undo was shown, so nothing was written. Get the
    /// finding and its preview again, and show the new diff.
    Changed(String),
    /// The fix can't be applied or undone, and why.
    Fix(String),
    /// The retro can't be prepared, or its answer can't be used, and why.
    Retro(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Database(e) => write!(f, "database: {e}"),
            Error::Prices(e) => write!(f, "prices: {e}"),
            Error::Config(e) => write!(f, "config.toml: {e}"),
            Error::Changed(file) => write!(f, "{file} has changed since; nothing was written"),
            Error::Fix(why) | Error::Retro(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Database(e)
    }
}
