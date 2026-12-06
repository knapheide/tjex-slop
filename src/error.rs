use std::fmt;

/// An error that is shown to the user in the status line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TjexError {
    pub msg: String,
}

impl TjexError {
    pub fn new(msg: impl Into<String>) -> Self {
        TjexError { msg: msg.into() }
    }
}

impl fmt::Display for TjexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.msg)
    }
}

impl std::error::Error for TjexError {}

impl From<std::io::Error> for TjexError {
    fn from(e: std::io::Error) -> Self {
        TjexError::new(e.to_string())
    }
}

pub type Result<T, E = TjexError> = std::result::Result<T, E>;
