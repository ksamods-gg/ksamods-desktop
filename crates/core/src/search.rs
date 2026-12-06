//! Local search over the index (RFC 0033: everything downstream of the
//! snapshot runs offline).

use crate::model::{Index, Listing};

/// Listings matching every word of `query`, best match first. Delisted
/// tombstones and unreadable entries never match. An empty query lists
/// everything by name.
pub fn search<'a>(index: &'a Index, query: &str) -> Vec<&'a Listing> {
    search_in(&index.listings, query)
}

/// [`search`] over other listings, such as the vehicles or saves.
pub fn search_in<'a>(listings: &'a [Listing], query: &str) -> Vec<&'a Listing> {
    let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut hits: Vec<(u32, &Listing)> = listings
        .iter()
        .filter(|l| !l.is_delisted() && l.authored.is_some())
        .filter_map(|l| {
            let mut total = 0;
            for term in &terms {
                total += score(l, term)?;
            }
            Some((total, l))
        })
        .collect();
    hits.sort_by(|(a, la), (b, lb)| {
        b.cmp(a)
            .then_with(|| la.name().to_lowercase().cmp(&lb.name().to_lowercase()))
    });
    hits.into_iter().map(|(_, l)| l).collect()
}

/// How well one lowercase term matches, or `None` when it doesn't match at all.
fn score(listing: &Listing, term: &str) -> Option<u32> {
    let authored = listing.authored.as_ref()?;
    let id = listing.id.to_lowercase();
    let name = authored.name.to_lowercase();
    let points = if id == term || name == term {
        100
    } else if name.starts_with(term) || id.starts_with(term) {
        50
    } else if name.contains(term) || id.contains(term) {
        30
    } else if authored.tags.iter().any(|t| t.to_lowercase() == term) {
        20
    } else if authored
        .authors
        .iter()
        .any(|a| a.to_lowercase().contains(term))
    {
        10
    } else if authored.summary.to_lowercase().contains(term) {
        5
    } else {
        return None;
    };
    Some(points)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::test_support::listing;
    use crate::model::{IndexState, IndexStatus};

    fn index() -> Index {
        let mut darksky = listing("DarkSky", vec![]);
        let a = darksky.authored.as_mut().unwrap();
        a.summary = "Dynamic skybox dimming".into();
        a.tags = vec!["visual".into()];

        let mut sky_ext = listing("SkyExtras", vec![]);
        sky_ext.authored.as_mut().unwrap().authors = vec!["Darko".into()];

        let mut gone = listing("DarkMatter", vec![]);
        gone.authored = None;
        gone.index_status = Some(IndexStatus {
            state: IndexState::Delisted,
            reason: None,
            since: None,
        });

        Index {
            listings: vec![sky_ext, darksky, gone, listing("Unrelated", vec![])],
            ..Default::default()
        }
    }

    fn ids(hits: Vec<&Listing>) -> Vec<&str> {
        hits.into_iter().map(|l| l.id.as_str()).collect()
    }

    #[test]
    fn name_match_beats_author_match_and_tombstones_are_hidden() {
        assert_eq!(ids(search(&index(), "dark")), ["DarkSky", "SkyExtras"]);
    }

    #[test]
    fn every_term_must_match() {
        assert_eq!(ids(search(&index(), "sky dimming")), ["DarkSky"]);
        assert!(search(&index(), "sky nothing").is_empty());
    }

    #[test]
    fn case_insensitive_and_tags() {
        assert_eq!(ids(search(&index(), "VISUAL")), ["DarkSky"]);
    }

    #[test]
    fn empty_query_lists_all_by_name() {
        assert_eq!(
            ids(search(&index(), "  ")),
            ["DarkSky", "SkyExtras", "Unrelated"]
        );
    }
}
