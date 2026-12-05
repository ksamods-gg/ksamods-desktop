//! KSA game versions per RFC 0017: `Year.Month.Build.Revision`, ordered by
//! revision alone.

use std::fmt;

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GameVersion {
    pub year: u32,
    pub month: u32,
    pub build: u32,
    pub revision: u64,
    /// A `-suffix` marks a build outside the public production stream.
    pub suffix: Option<String>,
}

impl GameVersion {
    /// Accepts what the game accepts: an optional `v`, an optional `-suffix`
    /// and an optional `+hash`. Anything else is `None` (shown as unknown).
    pub fn parse(text: &str) -> Option<GameVersion> {
        let text = text.trim();
        let text = text.strip_prefix('v').unwrap_or(text);
        let text = text.split_once('+').map_or(text, |(v, _)| v);
        let (numbers, suffix) = match text.split_once('-') {
            Some((n, s)) if !s.is_empty() => (n, Some(s.to_string())),
            Some(_) => return None,
            None => (text, None),
        };
        let mut parts = numbers.split('.');
        let mut next = || {
            parts
                .next()
                .filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        };
        let version = GameVersion {
            year: next()?.parse().ok()?,
            month: next()?.parse().ok()?,
            build: next()?.parse().ok()?,
            revision: next()?.parse().ok()?,
            suffix,
        };
        parts.next().is_none().then_some(version)
    }
}

/// Shown the way the game shows it, build counter included (RFC 0017).
impl fmt::Display for GameVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}.{}.{}.{}",
            self.year, self.month, self.build, self.revision
        )?;
        if let Some(suffix) = &self.suffix {
            write!(f, "-{suffix}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_shapes_the_game_accepts() {
        let v = GameVersion::parse("2026.11.25.5949").unwrap();
        assert_eq!((v.year, v.month, v.build, v.revision), (2026, 11, 25, 5949));
        assert_eq!(GameVersion::parse("v2026.8.3.5117").unwrap().revision, 5117);
        assert_eq!(
            GameVersion::parse("2026.8.3.5117+abc123").unwrap().revision,
            5117
        );
        let local = GameVersion::parse("2026.8.3.5117-LOCAL").unwrap();
        assert_eq!(local.suffix.as_deref(), Some("LOCAL"));
        assert_eq!(local.to_string(), "2026.8.3.5117-LOCAL");
    }

    #[test]
    fn rejects_other_shapes() {
        for bad in [
            "",
            "2026.8",
            "2026.8.3",
            "2026.8.3.5117.1",
            "a.b.c.d",
            "2026.8.3.-1",
            "2026.8.3.5117-",
        ] {
            assert!(GameVersion::parse(bad).is_none(), "{bad}");
        }
    }
}
