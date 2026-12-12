//! What setup offers, from the installed version against its own.

use crate::engine::identity::Installed;

/// The situation setup opens into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Existing {
    Fresh,
    Older(Installed),
    Same(Installed),
    Newer(Installed),
}

/// An installation with an unreadable version is treated as older, so it
/// can always be repaired by updating.
pub fn classify(found: Option<Installed>, setup: &semver::Version) -> Existing {
    let Some(found) = found else {
        return Existing::Fresh;
    };
    match found.version.as_ref().map(|v| v.cmp(setup)) {
        Some(std::cmp::Ordering::Equal) => Existing::Same(found),
        Some(std::cmp::Ordering::Greater) => Existing::Newer(found),
        _ => Existing::Older(found),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::identity::Installed;
    use semver::Version;

    fn found(v: Option<&str>) -> Option<Installed> {
        Some(Installed {
            dir: "C:\\Veil".into(),
            version: v.map(|v| Version::parse(v).unwrap()),
        })
    }

    #[test]
    fn classify_orders_prerelease() {
        let setup = Version::parse("1.1.0").unwrap();
        assert!(matches!(
            classify(found(Some("1.1.0-beta.1")), &setup),
            Existing::Older(_)
        ));
        assert!(matches!(
            classify(found(Some("1.0.2")), &setup),
            Existing::Older(_)
        ));
        assert!(matches!(
            classify(found(Some("1.1.0")), &setup),
            Existing::Same(_)
        ));
        assert!(matches!(
            classify(found(Some("1.2.0")), &setup),
            Existing::Newer(_)
        ));
        assert!(matches!(classify(found(None), &setup), Existing::Older(_)));
        assert!(matches!(classify(None, &setup), Existing::Fresh));
    }
}
