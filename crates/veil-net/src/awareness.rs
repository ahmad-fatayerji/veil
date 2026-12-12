//! Participant presence carried in a Loro `EphemeralStore`, sanitized like
//! `participantName`/`participantColor` in `packages/collaboration`.
use loro::LoroValue;
use std::collections::HashMap;

const DEFAULT_COLOR: &str = "#64748b";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Typing,
    Selecting,
    Document,
    Away,
}

impl Activity {
    fn as_str(self) -> &'static str {
        match self {
            Self::Typing => "typing",
            Self::Selecting => "selecting",
            Self::Document => "document",
            Self::Away => "away",
        }
    }

    fn parse(value: Option<&str>) -> Self {
        match value {
            Some("typing") => Self::Typing,
            Some("selecting") => Self::Selecting,
            Some("document") => Self::Document,
            _ => Self::Away,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkdownCursor {
    /// SHA-256 of the current canonical Markdown, followed on the wire by
    /// two little-endian UTF-8 byte offsets into that serialization.
    pub digest: [u8; 32],
    pub anchor: u32,
    pub head: u32,
}

impl MarkdownCursor {
    fn encode(&self) -> Vec<u8> {
        let mut bytes = self.digest.to_vec();
        bytes.extend(self.anchor.to_le_bytes());
        bytes.extend(self.head.to_le_bytes());
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let bytes: &[u8; 40] = bytes.try_into().ok()?;
        Some(Self {
            digest: bytes[..32].try_into().ok()?,
            anchor: u32::from_le_bytes(bytes[32..36].try_into().ok()?),
            head: u32::from_le_bytes(bytes[36..].try_into().ok()?),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Participant {
    pub peer_id: u64,
    pub name: String,
    pub color: String,
    pub activity: Activity,
    /// Encoded `veil-doc` cursors (anchor, head).
    pub cursor: Option<(Vec<u8>, Vec<u8>)>,
    pub markdown: Option<MarkdownCursor>,
    pub is_host: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalPresence {
    pub name: String,
    pub color: String,
    pub activity: Activity,
    pub cursor: Option<(Vec<u8>, Vec<u8>)>,
    pub markdown: Option<MarkdownCursor>,
}

pub fn participant_name(value: Option<&str>) -> String {
    let name: String = value.unwrap_or("").trim().chars().take(40).collect();
    if name.is_empty() {
        "Anonymous".into()
    } else {
        name
    }
}

pub fn participant_color(value: Option<&str>) -> String {
    match value {
        Some(color)
            if color.len() == 7
                && color.starts_with('#')
                && color[1..].bytes().all(|b| b.is_ascii_hexdigit()) =>
        {
            color.into()
        }
        _ => DEFAULT_COLOR.into(),
    }
}

pub(crate) fn encode_presence(presence: &LocalPresence, host: bool) -> LoroValue {
    let mut map: HashMap<String, LoroValue> = HashMap::new();
    map.insert("name".into(), presence.name.as_str().into());
    map.insert("color".into(), presence.color.as_str().into());
    map.insert("activity".into(), presence.activity.as_str().into());
    map.insert("host".into(), host.into());
    if let Some(source) = &presence.markdown {
        map.insert("markdownV1".into(), source.encode().into());
    } else if let Some((anchor, head)) = &presence.cursor {
        map.insert("anchor".into(), anchor.clone().into());
        map.insert("head".into(), head.clone().into());
    }
    map.into()
}

pub(crate) fn decode_participant(key: &str, value: &LoroValue) -> Option<Participant> {
    let peer_id = key.parse::<u64>().ok()?;
    let map = match value {
        LoroValue::Map(map) => Some(map),
        _ => None,
    };
    let get = |name: &str| map.and_then(|map| map.get(name));
    let text = |name: &str| match get(name) {
        Some(LoroValue::String(value)) => Some(value.to_string()),
        _ => None,
    };
    let binary = |name: &str| match get(name) {
        Some(LoroValue::Binary(value)) => Some(value.to_vec()),
        _ => None,
    };
    Some(Participant {
        peer_id,
        name: participant_name(text("name").as_deref()),
        color: participant_color(text("color").as_deref()),
        activity: Activity::parse(text("activity").as_deref()),
        cursor: binary("anchor").zip(binary("head")),
        markdown: match get("markdownV1") {
            Some(LoroValue::Binary(bytes)) => MarkdownCursor::decode(bytes),
            _ => None,
        },
        is_host: matches!(get("host"), Some(LoroValue::Bool(true))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_colors_sanitized() {
        assert_eq!(participant_name(Some("  Ada  ")), "Ada");
        assert_eq!(participant_name(Some("   ")), "Anonymous");
        assert_eq!(participant_name(None), "Anonymous");
        assert_eq!(participant_name(Some(&"x".repeat(60))).chars().count(), 40);
        assert_eq!(participant_color(Some("#A1b2C3")), "#A1b2C3");
        assert_eq!(participant_color(Some("red")), "#64748b");
        assert_eq!(participant_color(Some("#12345")), "#64748b");
        assert_eq!(participant_color(None), "#64748b");
    }

    #[test]
    fn markdown_presence_is_optional_and_separate_from_rich_cursors() {
        let local = LocalPresence {
            name: "Ada".into(),
            color: "#77aabb".into(),
            activity: Activity::Typing,
            cursor: None,
            markdown: Some(MarkdownCursor {
                digest: [9; 32],
                anchor: 101,
                head: 12,
            }),
        };
        let value = encode_presence(&local, false);
        let remote = decode_participant("42", &value).unwrap();
        assert_eq!(remote.markdown, local.markdown);
        assert!(remote.cursor.is_none());
        assert_eq!(remote.activity, Activity::Typing);
        assert!(MarkdownCursor::decode(&[0; 39]).is_none());
        assert!(MarkdownCursor::decode(&[0; 41]).is_none());
    }

    #[test]
    fn presence_round_trips_and_sanitizes_remote_values() {
        let local = LocalPresence {
            name: "Grace".into(),
            color: "#00ff00".into(),
            activity: Activity::Selecting,
            cursor: Some((vec![1, 2], vec![3])),
            markdown: None,
        };
        let value = encode_presence(&local, true);
        let participant = decode_participant("42", &value).unwrap();
        assert_eq!(
            participant,
            Participant {
                peer_id: 42,
                name: "Grace".into(),
                color: "#00ff00".into(),
                activity: Activity::Selecting,
                cursor: Some((vec![1, 2], vec![3])),
                markdown: None,
                is_host: true,
            }
        );
        let hostile = encode_presence(
            &LocalPresence {
                name: "  ".into(),
                color: "url(javascript:)".into(),
                activity: Activity::Typing,
                cursor: None,
                markdown: None,
            },
            false,
        );
        let participant = decode_participant("7", &hostile).unwrap();
        assert_eq!(participant.name, "Anonymous");
        assert_eq!(participant.color, "#64748b");
        assert!(!participant.is_host);
        assert_eq!(decode_participant("not-a-peer", &value), None);
        assert_eq!(
            decode_participant("1", &LoroValue::from("x"))
                .unwrap()
                .activity,
            Activity::Away
        );
    }
}
