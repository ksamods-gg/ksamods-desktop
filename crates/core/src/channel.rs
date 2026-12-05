//! Release channels: which `release_status` values a user wants offered.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::model::{Listing, Release, ReleaseStatus};

/// Each channel includes the ones above it: `testing` also offers stable
/// releases, `dev` offers everything.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Channel {
    #[default]
    Stable,
    Testing,
    Dev,
}

impl Channel {
    pub const ALL: [Channel; 3] = [Channel::Stable, Channel::Testing, Channel::Dev];

    pub fn accepts(self, status: ReleaseStatus) -> bool {
        match status {
            ReleaseStatus::Stable => true,
            ReleaseStatus::Testing => self != Channel::Stable,
            ReleaseStatus::Dev => self == Channel::Dev,
            ReleaseStatus::Unknown => false,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Testing => "testing",
            Channel::Dev => "dev",
        }
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

impl FromStr for Channel {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Channel::ALL
            .into_iter()
            .find(|c| c.as_str().eq_ignore_ascii_case(s))
            .ok_or_else(|| s.to_string())
    }
}

/// The newest release the channel offers, by SemVer order. Yanked releases are
/// never offered (RFC 0031), and a version that doesn't parse can't be ordered,
/// so it's skipped.
pub fn latest(listing: &Listing, channel: Channel) -> Option<&Release> {
    listing
        .releases
        .iter()
        .filter(|r| !r.yanked && channel.accepts(r.release_status))
        .filter_map(|r| Some((r.semver()?, r)))
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, r)| r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::test_support::{listing, release};

    #[test]
    fn channels_include_the_ones_above() {
        let l = listing(
            "A",
            vec![
                release("1.0.0", ReleaseStatus::Stable),
                release("1.1.0-rc.1", ReleaseStatus::Testing),
                release("1.1.0-nightly.2", ReleaseStatus::Dev),
            ],
        );
        assert_eq!(latest(&l, Channel::Stable).unwrap().version, "1.0.0");
        assert_eq!(latest(&l, Channel::Testing).unwrap().version, "1.1.0-rc.1");
        assert_eq!(latest(&l, Channel::Dev).unwrap().version, "1.1.0-rc.1");
    }

    #[test]
    fn semver_order_not_string_order() {
        let l = listing(
            "A",
            vec![
                release("0.9.0", ReleaseStatus::Stable),
                release("0.20.0", ReleaseStatus::Stable),
                release("0.3.0", ReleaseStatus::Stable),
            ],
        );
        assert_eq!(latest(&l, Channel::Stable).unwrap().version, "0.20.0");
    }

    #[test]
    fn yanked_and_unparsable_are_skipped() {
        let mut yanked = release("2.0.0", ReleaseStatus::Stable);
        yanked.yanked = true;
        let l = listing(
            "A",
            vec![
                release("1.0.0", ReleaseStatus::Stable),
                yanked,
                release("not-a-version", ReleaseStatus::Stable),
            ],
        );
        assert_eq!(latest(&l, Channel::Stable).unwrap().version, "1.0.0");
    }

    #[test]
    fn nothing_on_the_channel() {
        let l = listing("A", vec![release("1.0.0-nightly.1", ReleaseStatus::Dev)]);
        assert!(latest(&l, Channel::Stable).is_none());
    }

    #[test]
    fn parses_names() {
        assert_eq!("Testing".parse::<Channel>(), Ok(Channel::Testing));
        assert!("beta".parse::<Channel>().is_err());
    }
}
