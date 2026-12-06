use serde::Deserialize;
use serde_json::Value;

use ksamods_core::model::{Index, Listing, Pack, SNAPSHOT_VERSION, Sources, Unreadable};

use crate::Error;

#[derive(Deserialize)]
struct Raw {
    snapshot_version: u32,
    #[serde(default)]
    sources: Sources,
    #[serde(default)]
    listings: Vec<Value>,
    #[serde(default)]
    packs: Vec<Value>,
    #[serde(default)]
    vehicles: Vec<Value>,
    #[serde(default)]
    saves: Vec<Value>,
    #[serde(default)]
    game_versions: Option<GameVersions>,
}

#[derive(Deserialize)]
struct GameVersions {
    #[serde(default)]
    versions: Vec<String>,
}

/// Parses a snapshot. Each listing and pack is read on its own, so one this
/// client can't read lands in `unreadable` instead of failing the whole index
/// (RFC 0031: never silently dropped).
pub fn parse(bytes: &[u8]) -> Result<Index, Error> {
    let raw: Raw = serde_json::from_slice(bytes).map_err(|e| Error::Invalid(e.to_string()))?;
    if raw.snapshot_version != SNAPSHOT_VERSION {
        return Err(Error::UnsupportedSnapshot(raw.snapshot_version));
    }

    let mut unreadable = Vec::new();
    let listings = read_each::<Listing>(raw.listings, &mut unreadable);
    let packs = read_each::<Pack>(raw.packs, &mut unreadable);
    let vehicles = read_each::<Listing>(raw.vehicles, &mut unreadable);
    let saves = read_each::<Listing>(raw.saves, &mut unreadable);
    Ok(Index {
        sources: raw.sources,
        listings,
        packs,
        vehicles,
        saves,
        game_versions: raw.game_versions.map(|g| g.versions).unwrap_or_default(),
        unreadable,
    })
}

fn read_each<T: serde::de::DeserializeOwned>(
    values: Vec<Value>,
    unreadable: &mut Vec<Unreadable>,
) -> Vec<T> {
    values
        .into_iter()
        .filter_map(|value| {
            let id = value.get("id").and_then(Value::as_str).map(str::to_string);
            serde_json::from_value(value)
                .map_err(|e| {
                    unreadable.push(Unreadable {
                        id,
                        error: e.to_string(),
                    })
                })
                .ok()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ksamods_core::model::{DependencyKind, IndexState, ReleaseStatus};

    const SNAPSHOT: &str = r#"{
      "snapshot_version": 1,
      "sources": { "authored": { "repository": "KSAModding/content-index", "commit": "abc" } },
      "listings": [
        {
          "id": "DarkSky",
          "authored": {
            "spec_version": 1, "id": "DarkSky", "type": "mod", "name": "DarkSky",
            "authors": ["Someone"], "abstract": "Dynamic skybox dimming", "license": "MIT",
            "links": { "forums": "https://forums.example/1" },
            "loader": { "id": "StarMap", "min": "0.4.0" },
            "some_future_field": { "ignored": true }
          },
          "releases": [{
            "spec_version": 1, "id": "DarkSky", "type": "mod", "version": "1.2.0",
            "release_status": "stable",
            "download": { "url": "https://example.invalid/d.zip", "sha256": "AB", "size": 10 },
            "dependencies": [
              { "id": "Other", "kind": "conflict" },
              { "any_of": [{ "id": "X" }, { "id": "Y", "min": "1.0.0" }], "kind": "required" },
              { "id": "Z", "kind": "some-new-kind" }
            ]
          }, {
            "spec_version": 1, "id": "DarkSky", "type": "mod", "version": "1.3.0-nightly.1",
            "release_status": "nightly-ish",
            "download": { "url": "https://example.invalid/n.zip", "sha256": "CD", "size": 10 }
          }]
        },
        { "id": "Gone", "index_status": { "state": "delisted", "since": "2026-01-01" } },
        { "id": "Broken", "authored": { "spec_version": 1 } }
      ],
      "packs": [{ "id": "Starter", "versions": [{ "authored": {
        "id": "Starter", "name": "Starter", "version": "1.0.0",
        "mods": [{ "id": "DarkSky", "version": "1.2.0" }]
      } }] }],
      "game_versions": { "versions": ["2026.8.3.5117"] }
    }"#;

    #[test]
    fn reads_the_snapshot_shape() {
        let index = parse(SNAPSHOT.as_bytes()).unwrap();
        let darksky = index.listing("darksky").expect("ids are case-insensitive");
        assert_eq!(darksky.releases.len(), 2);
        assert_eq!(darksky.releases[1].release_status, ReleaseStatus::Unknown);

        let deps = &darksky.releases[0].dependencies;
        assert_eq!(deps[0].kind, DependencyKind::Conflict);
        assert_eq!(deps[1].any_of.len(), 2);
        assert_eq!(deps[2].kind, DependencyKind::Unknown);

        let gone = index.listing("Gone").unwrap();
        assert!(gone.is_delisted());
        assert_eq!(
            gone.index_status.as_ref().unwrap().state,
            IndexState::Delisted
        );

        assert_eq!(
            index.pack("starter").unwrap().versions[0]
                .authored
                .mods
                .len(),
            1
        );
        assert_eq!(index.game_versions, ["2026.8.3.5117"]);
    }

    #[test]
    fn a_broken_listing_is_reported_not_fatal() {
        let index = parse(SNAPSHOT.as_bytes()).unwrap();
        assert!(index.listing("Broken").is_none());
        assert_eq!(index.unreadable.len(), 1);
        assert_eq!(index.unreadable[0].id.as_deref(), Some("Broken"));
    }

    #[test]
    fn rejects_other_snapshot_versions() {
        let err = parse(br#"{ "snapshot_version": 2 }"#).unwrap_err();
        assert!(matches!(err, Error::UnsupportedSnapshot(2)));
    }

    #[test]
    fn rejects_garbage() {
        assert!(matches!(parse(b"<html>").unwrap_err(), Error::Invalid(_)));
    }
}
