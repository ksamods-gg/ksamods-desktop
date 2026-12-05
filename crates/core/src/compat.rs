//! Game-build compatibility of a release: RFC 0017, with the table of RFC 0091
//! (`game_max` blocks too; there is no "untested" any more).

use serde::Serialize;

use crate::game_version::GameVersion;
use crate::model::Release;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Compat {
    Compatible,
    /// Blocks the install.
    Incompatible,
    /// No game build known, or no usable `game_min`: warn, let the user go on.
    Unknown,
}

/// `game_revision` is the installed game's revision, if one was found.
pub fn of(release: &Release, game_revision: Option<u64>) -> Compat {
    let Some(r) = game_revision else {
        return Compat::Unknown;
    };
    // The stamped revision first; a full version string also carries one.
    // A month ("2026.7") without a stamped revision can't be resolved offline.
    let revision = |stamped: Option<u64>, text: &Option<String>| {
        stamped.or_else(|| {
            text.as_deref()
                .and_then(GameVersion::parse)
                .map(|v| v.revision)
        })
    };
    let Some(min) = revision(release.game_min_revision, &release.game_min) else {
        return Compat::Unknown;
    };
    let max = revision(release.game_max_revision, &release.game_max);
    if r < min || max.is_some_and(|max| r > max) {
        Compat::Incompatible
    } else {
        Compat::Compatible
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ReleaseStatus;
    use crate::model::test_support::release;

    #[test]
    fn follows_the_rfc_0091_table() {
        let mut r = release("1.0.0", ReleaseStatus::Stable);
        assert_eq!(of(&r, Some(5000)), Compat::Unknown);
        r.game_min_revision = Some(5000);
        assert_eq!(of(&r, None), Compat::Unknown);
        assert_eq!(of(&r, Some(4999)), Compat::Incompatible);
        assert_eq!(of(&r, Some(5000)), Compat::Compatible);
        r.game_max = Some("2026.11.25.5949".into());
        assert_eq!(of(&r, Some(5949)), Compat::Compatible);
        assert_eq!(of(&r, Some(5950)), Compat::Incompatible);
    }
}
