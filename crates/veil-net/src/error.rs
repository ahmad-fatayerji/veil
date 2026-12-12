use std::borrow::Cow;

/// A networking failure. `Display` is the exact user-facing text the desktop
/// client already shows (and that UI code matches), never a secret.
#[derive(thiserror::Error, Clone, Debug, PartialEq, Eq)]
pub enum NetError {
    #[error("{0}")]
    Message(Cow<'static, str>),
    #[error(transparent)]
    Protocol(#[from] veil_protocol::ProtocolError),
}

impl From<&'static str> for NetError {
    fn from(value: &'static str) -> Self {
        Self::Message(Cow::Borrowed(value))
    }
}

impl From<String> for NetError {
    fn from(value: String) -> Self {
        Self::Message(Cow::Owned(value))
    }
}
