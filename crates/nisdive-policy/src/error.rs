#[derive(Debug)]
pub enum PolicyError {
    Io(std::io::Error),
    Audit(String),
    Profile(String),
}

impl std::fmt::Display for PolicyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(err) => write!(f, "file error: {err}"),
            Self::Audit(msg) => write!(f, "audit log: {msg}"),
            Self::Profile(msg) => write!(f, "lane profile: {msg}"),
        }
    }
}

impl std::error::Error for PolicyError {}

impl From<std::io::Error> for PolicyError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}
