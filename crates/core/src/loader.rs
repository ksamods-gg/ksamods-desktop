//! Which loader, at which version, an instance launches through.
//!
//! The game itself can't run an instance (research/ksa-mod-loading.md), so
//! every launch goes through a loader that takes an instance path
//! (RFC 0049). The enabled mods' `loader` bounds pick it; the instance pins
//! the version until those bounds rule it out.

use semver::Version;
use serde::Serialize;

use crate::channel::Channel;
use crate::compat::{self, Compat};
use crate::model::{ContentType, Index, Listing, Release};
use crate::resolve::Range;

/// One enabled mod in the instance.
pub struct EnabledMod<'a> {
    pub id: &'a str,
    pub version: &'a str,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Choice {
    pub id: String,
    pub version: String,
    /// Different from the pin the instance had (or it had none).
    pub changed: bool,
    /// The mods that asked for this loader; empty when it's the default.
    pub needed_by: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "problem", rename_all = "snake_case")]
pub enum Problem {
    /// Only one loader runs at a time.
    TwoLoaders {
        a: String,
        a_by: String,
        b: String,
        b_by: String,
    },
    NotInIndex {
        id: String,
    },
    /// No release fits every mod's bounds and the game build.
    NoRelease {
        id: String,
        range: Range,
    },
    /// The listing doesn't say how to install or start it (RFC 0035).
    Undescribed {
        id: String,
    },
    /// It can't be told which instance to run (RFC 0049).
    NoInstanceSupport {
        id: String,
    },
}

pub fn choose(
    index: &Index,
    mods: &[EnabledMod],
    pinned: Option<(&str, &str)>,
    channel: Channel,
    game_revision: Option<u64>,
) -> Result<Choice, Problem> {
    // What each enabled mod's installed release asks for.
    let mut wanted: Vec<(String, String, Range)> = Vec::new(); // (loader, mod, range)
    for m in mods {
        let release = index
            .listing(m.id)
            .and_then(|l| l.releases.iter().find(|r| r.version == m.version));
        if let Some(bound) = release.and_then(|r| r.loader.as_ref()) {
            let range = Range {
                min: Some(bound.min.clone()),
                max: bound.max.clone(),
            };
            wanted.push((bound.id.clone(), m.id.to_string(), range));
        }
    }
    if let Some((a, a_by, _)) = wanted.first()
        && let Some((b, b_by, _)) = wanted.iter().find(|(l, _, _)| !l.eq_ignore_ascii_case(a))
    {
        return Err(Problem::TwoLoaders {
            a: a.clone(),
            a_by: a_by.clone(),
            b: b.clone(),
            b_by: b_by.clone(),
        });
    }

    let id = match wanted.first() {
        Some((id, _, _)) => id.clone(),
        None => match pinned {
            Some((id, _)) => id.to_string(),
            None => most_used(index).ok_or(Problem::NotInIndex { id: String::new() })?,
        },
    };
    let listing = index
        .listing(&id)
        .filter(|l| {
            l.authored
                .as_ref()
                .is_some_and(|a| a.content_type == ContentType::ModLoader)
        })
        .ok_or_else(|| Problem::NotInIndex { id: id.clone() })?;
    let provides = listing.authored.as_ref().and_then(|a| a.provides.as_ref());
    if provides.and_then(|p| p.launch.as_ref()).is_none() {
        return Err(Problem::Undescribed {
            id: listing.id.clone(),
        });
    }
    if provides
        .and_then(|p| p.instance.as_ref())
        .is_none_or(|i| i.flag.is_none() && i.variable.is_none())
    {
        return Err(Problem::NoInstanceSupport {
            id: listing.id.clone(),
        });
    }

    let ranges: Vec<&Range> = wanted.iter().map(|(_, _, r)| r).collect();
    let fits = |r: &Release| {
        ranges.iter().all(|range| range.contains(&r.version))
            && compat::of(r, game_revision) != Compat::Incompatible
            && r.download.unavailable_since.is_none()
    };
    let needed_by = wanted.iter().map(|(_, m, _)| m.clone()).collect();
    // A pin holds while it still fits; an installed loader stays usable even
    // if it was yanked later.
    if let Some((pid, pver)) = pinned
        && pid.eq_ignore_ascii_case(&listing.id)
        && let Some(r) = listing.releases.iter().find(|r| r.version == pver)
        && fits(r)
    {
        return Ok(Choice {
            id: listing.id.clone(),
            version: r.version.clone(),
            changed: false,
            needed_by,
        });
    }
    let newest = listing
        .releases
        .iter()
        .filter(|r| !r.yanked && channel.accepts(r.release_status) && fits(r))
        .filter_map(|r| Some((Version::parse(&r.version).ok()?, r)))
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, r)| r)
        .ok_or_else(|| Problem::NoRelease {
            id: listing.id.clone(),
            range: merged(&ranges),
        })?;
    Ok(Choice {
        id: listing.id.clone(),
        version: newest.version.clone(),
        changed: true,
        needed_by,
    })
}

/// The loader the most listings ask for: the default for an instance whose
/// mods need none.
fn most_used(index: &Index) -> Option<String> {
    let loaders: Vec<&Listing> = index
        .listings
        .iter()
        .filter(|l| {
            l.authored
                .as_ref()
                .is_some_and(|a| a.content_type == ContentType::ModLoader)
        })
        .collect();
    loaders
        .iter()
        .max_by_key(|loader| {
            index
                .listings
                .iter()
                .filter(|l| {
                    l.releases.iter().any(|r| {
                        r.loader
                            .as_ref()
                            .is_some_and(|b| b.id.eq_ignore_ascii_case(&loader.id))
                    })
                })
                .count()
        })
        .map(|l| l.id.clone())
}

/// The tightest bounds, for the message when nothing fits.
fn merged(ranges: &[&Range]) -> Range {
    let parse = |v: &Option<String>| v.as_deref().and_then(|v| Version::parse(v).ok());
    let min = ranges
        .iter()
        .filter_map(|r| parse(&r.min))
        .max()
        .map(|v| v.to_string());
    let max = ranges
        .iter()
        .filter_map(|r| parse(&r.max))
        .min()
        .map(|v| v.to_string());
    Range { min, max }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::test_support::{listing, release};
    use crate::model::{InstanceHandover, LoaderBound, Provides, ReleaseStatus};

    fn loader(id: &str, versions: &[&str]) -> Listing {
        let mut l = listing(
            id,
            versions
                .iter()
                .map(|v| release(v, ReleaseStatus::Stable))
                .collect(),
        );
        let a = l.authored.as_mut().unwrap();
        a.content_type = ContentType::ModLoader;
        a.provides = Some(Provides {
            launch: Some("L.exe".into()),
            instance: Some(InstanceHandover {
                flag: Some("-InstancePath".into()),
                variable: None,
            }),
            ..Default::default()
        });
        l
    }

    fn code_mod(id: &str, loader: &str, min: &str) -> Listing {
        let mut r = release("1.0.0", ReleaseStatus::Stable);
        r.loader = Some(LoaderBound {
            id: loader.into(),
            min: min.into(),
            max: None,
        });
        listing(id, vec![r])
    }

    fn index() -> Index {
        Index {
            listings: vec![
                loader("StarMap", &["0.4.0", "0.5.0", "0.5.4"]),
                loader("Oxidizer", &["0.15.0"]),
                code_mod("A", "StarMap", "0.5.0"),
                code_mod("B", "StarMap", "0.4.0"),
                code_mod("R", "Oxidizer", "0.1.0"),
                listing("Parts", vec![release("1.0.0", ReleaseStatus::Stable)]),
            ],
            ..Default::default()
        }
    }

    fn on(mods: &[&str]) -> Vec<EnabledMod<'static>> {
        mods.iter()
            .map(|id| EnabledMod {
                id: Box::leak(id.to_string().into_boxed_str()),
                version: "1.0.0",
            })
            .collect()
    }

    #[test]
    fn mods_pick_the_loader_and_a_pin_holds_while_it_fits() {
        let idx = index();
        let c = choose(&idx, &on(&["A", "B"]), None, Channel::Stable, None).unwrap();
        assert_eq!(
            (c.id.as_str(), c.version.as_str(), c.changed),
            ("StarMap", "0.5.4", true)
        );
        let c = choose(
            &idx,
            &on(&["A"]),
            Some(("StarMap", "0.5.0")),
            Channel::Stable,
            None,
        )
        .unwrap();
        assert_eq!((c.version.as_str(), c.changed), ("0.5.0", false));
        // A pin below a mod's minimum moves up.
        let c = choose(
            &idx,
            &on(&["A"]),
            Some(("StarMap", "0.4.0")),
            Channel::Stable,
            None,
        )
        .unwrap();
        assert_eq!((c.version.as_str(), c.changed), ("0.5.4", true));
    }

    #[test]
    fn no_code_mods_means_the_pin_or_the_most_used_loader() {
        let idx = index();
        assert_eq!(
            choose(&idx, &on(&["Parts"]), None, Channel::Stable, None)
                .unwrap()
                .id,
            "StarMap"
        );
        let c = choose(
            &idx,
            &[],
            Some(("Oxidizer", "0.15.0")),
            Channel::Stable,
            None,
        )
        .unwrap();
        assert_eq!((c.id.as_str(), c.changed), ("Oxidizer", false));
    }

    #[test]
    fn problems() {
        let mut idx = index();
        assert!(matches!(
            choose(&idx, &on(&["A", "R"]), None, Channel::Stable, None),
            Err(Problem::TwoLoaders { .. })
        ));
        idx.listings.push(code_mod("Z", "StarMap", "9.0.0"));
        assert!(matches!(
            choose(&idx, &on(&["Z"]), None, Channel::Stable, None),
            Err(Problem::NoRelease { .. })
        ));
        idx.listings[0]
            .authored
            .as_mut()
            .unwrap()
            .provides
            .as_mut()
            .unwrap()
            .instance = None;
        assert!(matches!(
            choose(&idx, &on(&["A"]), None, Channel::Stable, None),
            Err(Problem::NoInstanceSupport { .. })
        ));
    }
}
