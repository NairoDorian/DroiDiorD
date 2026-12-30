/// Backend error. `Display` is the text shown to the user (after
/// [`crate::friendly::classify`] has had a chance to replace it with a hint).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("scrcpy was not found. Install it from Settings, or set a custom folder.")]
    BinaryNotFound,

    #[error("adb was not found. Install scrcpy from Settings (it ships adb), or set a custom folder.")]
    AdbNotFound,

    #[error("device not found: {0}")]
    DeviceNotFound(String),

    #[error("{0}")]
    Other(String),
}

impl Error {
    pub fn other(message: impl Into<String>) -> Self {
        Self::Other(message.into())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
