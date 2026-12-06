//! `ksamods://` links (M8), which the installer registers and ksamods.gg's
//! Install buttons open.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// `ksamods://mod/<id>`: that mod's page.
    Mod(String),
}

pub const SCHEME: &str = "ksamods://";

/// The link `url` names, or `None` for anything else. Ids follow RFC 0031:
/// ASCII letters and digits, `-`, `_` and `.`, 1 to 64 characters.
pub fn parse(url: &str) -> Option<Link> {
    let url = url.trim();
    let rest = url
        .get(..SCHEME.len())
        .filter(|s| s.eq_ignore_ascii_case(SCHEME))
        .map(|_| &url[SCHEME.len()..])?;
    // A browser may add a query, a fragment or a trailing slash.
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let mut parts = rest.trim_end_matches('/').splitn(2, '/');
    let (kind, id) = (parts.next()?, parts.next()?);
    let valid = (1..=64).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    match kind.to_ascii_lowercase().as_str() {
        "mod" if valid => Some(Link::Mod(id.to_string())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_links() {
        let m = |id: &str| Some(Link::Mod(id.into()));
        assert_eq!(parse("ksamods://mod/DeltaVMap"), m("DeltaVMap"));
        assert_eq!(
            parse("KSAMODS://Mod/Oxidizer.StarMap/"),
            m("Oxidizer.StarMap")
        );
        assert_eq!(parse("ksamods://mod/a-b_c?from=site#x"), m("a-b_c"));
        for bad in [
            "",
            "ksamods://",
            "ksamods://mod/",
            "ksamods://mod/a/b",
            "ksamods://mod/a%20b",
            "ksamods://mod/../x",
            "ksamods://pack/x",
            "https://ksamods.gg/mod/x",
            "ksamods:mod/x",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(parse(&format!("ksamods://mod/{}", "a".repeat(65))), None);
    }
}
