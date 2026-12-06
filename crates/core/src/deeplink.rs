//! `ksamods://` links (M8), which the installer registers and ksamods.gg's
//! Install buttons open.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// `ksamods://mod/<id>`: that mod's page.
    Mod(String),
    /// `ksamods://pack/<id>`: that pack in Discover.
    Pack(String),
    /// `ksamods://vehicle/<id>`: that shared vehicle in Discover.
    Vehicle(String),
    /// `ksamods://save/<id>`: that shared save in Discover.
    Save(String),
    /// `ksamods://instance/<id>`: someone's shared instance, to set it up.
    Instance(String),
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
    if !valid {
        return None;
    }
    let id = id.to_string();
    match kind.to_ascii_lowercase().as_str() {
        "mod" => Some(Link::Mod(id)),
        "pack" => Some(Link::Pack(id)),
        "vehicle" => Some(Link::Vehicle(id)),
        "save" => Some(Link::Save(id)),
        "instance" => Some(Link::Instance(id)),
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
            "ksamods://profile/x",
            "https://ksamods.gg/mod/x",
            "ksamods:mod/x",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(parse(&format!("ksamods://mod/{}", "a".repeat(65))), None);
    }

    #[test]
    fn pack_vehicle_and_save_links() {
        assert_eq!(
            parse("ksamods://pack/Career"),
            Some(Link::Pack("Career".into()))
        );
        assert_eq!(
            parse("ksamods://Vehicle/hopper-2/"),
            Some(Link::Vehicle("hopper-2".into()))
        );
        assert_eq!(parse("ksamods://save/s1?x"), Some(Link::Save("s1".into())));
        assert_eq!(parse("ksamods://pack/a/b"), None);
        assert_eq!(
            parse("ksamods://instance/Ab12Cd34Ef56Gh78Ij90Kl12"),
            Some(Link::Instance("Ab12Cd34Ef56Gh78Ij90Kl12".into()))
        );
    }
}
