//! The actions the search box lists, in the spec's display order.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SearchAction {
    NewDocument,
    OpenDocument,
    JoinDocument,
    SaveDocument,
    SaveDocumentAs,
    Share,
    CopyInvite,
    People,
    ToggleOverlay,
    Settings,
    CloseDocument,
}

impl SearchAction {
    pub const ALL: [Self; 11] = [
        Self::NewDocument,
        Self::OpenDocument,
        Self::JoinDocument,
        Self::SaveDocument,
        Self::SaveDocumentAs,
        Self::Share,
        Self::CopyInvite,
        Self::People,
        Self::ToggleOverlay,
        Self::Settings,
        Self::CloseDocument,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::NewDocument => "New document",
            Self::OpenDocument => "Open document…",
            Self::JoinDocument => "Join with a link",
            Self::SaveDocument => "Save document",
            Self::SaveDocumentAs => "Save document as…",
            Self::Share => "Share…",
            Self::CopyInvite => "Copy invite link",
            Self::People => "People",
            Self::ToggleOverlay => "Show / hide overlay",
            Self::Settings => "Settings",
            Self::CloseDocument => "Close document",
        }
    }
}
