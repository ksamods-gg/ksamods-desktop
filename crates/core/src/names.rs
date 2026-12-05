//! Names that become folder names (instances now, saves and vehicles in M8).
//! One rule for every OS, Windows' being the strictest, so a library can move
//! between machines.

use serde::Serialize;

pub const MAX_LEN: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum NameProblem {
    Empty,
    TooLong {
        max: usize,
    },
    /// A character Windows doesn't allow in a file name, or a control character.
    Character(char),
    /// Windows silently drops trailing dots and spaces, and leading spaces are
    /// near-invisible; neither is allowed.
    EdgeSpaceOrDot,
    /// `CON`, `NUL`, `COM1` and the like, also with an extension (`CON.txt`).
    Reserved,
}

const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

pub fn check(name: &str) -> Result<(), NameProblem> {
    if name.is_empty() {
        return Err(NameProblem::Empty);
    }
    if name.chars().count() > MAX_LEN {
        return Err(NameProblem::TooLong { max: MAX_LEN });
    }
    if let Some(c) = name.chars().find(|c| {
        c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return Err(NameProblem::Character(c));
    }
    if name.starts_with(' ')
        || name.ends_with(' ')
        || name.ends_with('.')
        || name == "."
        || name == ".."
    {
        return Err(NameProblem::EdgeSpaceOrDot);
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
        return Err(NameProblem::Reserved);
    }
    Ok(())
}

/// Folder names compare case-insensitively on Windows, so two names that
/// differ only in case are the same name.
pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_ordinary_names() {
        for ok in [
            "Career",
            "My modded game",
            "Run 2 (RSS)",
            "Ünïcode ok",
            "a.b",
        ] {
            assert_eq!(check(ok), Ok(()), "{ok}");
        }
    }

    #[test]
    fn rejects_what_windows_rejects() {
        assert_eq!(check(""), Err(NameProblem::Empty));
        assert_eq!(
            check(&"x".repeat(65)),
            Err(NameProblem::TooLong { max: 64 })
        );
        assert_eq!(check("a/b"), Err(NameProblem::Character('/')));
        assert_eq!(check("what?"), Err(NameProblem::Character('?')));
        assert_eq!(check("tab\there"), Err(NameProblem::Character('\t')));
        assert_eq!(check("trailing."), Err(NameProblem::EdgeSpaceOrDot));
        assert_eq!(check(" lead"), Err(NameProblem::EdgeSpaceOrDot));
        assert_eq!(check(".."), Err(NameProblem::EdgeSpaceOrDot));
        assert_eq!(check("con"), Err(NameProblem::Reserved));
        assert_eq!(check("LPT1.txt"), Err(NameProblem::Reserved));
        assert_eq!(check("Console"), Ok(()));
    }

    #[test]
    fn case_insensitive_sameness() {
        assert!(same("Career", "career"));
        assert!(!same("Career", "Career 2"));
    }
}
