/// A failed native operation, with the 1.x error code and user-facing text
/// (`OverlayError` in 1.x).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct PlatformError {
    pub code: &'static str,
    pub message: String,
}

impl PlatformError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new("UNSUPPORTED", message)
    }

    pub fn native(error: impl std::fmt::Display) -> Self {
        Self::new("NATIVE_ERROR", error.to_string())
    }

    pub fn storage(error: impl std::fmt::Display) -> Self {
        Self::new("STORAGE_ERROR", error.to_string())
    }
}
