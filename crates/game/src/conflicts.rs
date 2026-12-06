//! Mods clashing on game data (M14). Each mod has its own folder, so files
//! never overwrite each other; two mods can still define or patch the same
//! part, material or texture Id. The game reads mods in load order, so the
//! last one probably wins.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One Id that two or more mods touch.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Clash {
    /// The element, e.g. `Part` or `PbrMaterial`.
    pub kind: String,
    pub id: String,
    /// The mods touching it, in load order; the last probably wins.
    pub mods: Vec<Touch>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Touch {
    pub id: String,
    /// It changes the entry (`Modify`) instead of defining it.
    pub patch: bool,
}

/// The clashes between `mods`, given as (mod id, folder) in load order.
pub fn find(mods: &[(String, PathBuf)]) -> Vec<Clash> {
    let mut seen: BTreeMap<(String, String), Vec<Touch>> = BTreeMap::new();
    for (id, folder) in mods {
        let mut mine: BTreeSet<(String, String, bool)> = BTreeSet::new();
        let mut files = Vec::new();
        xml_files(folder, &mut files);
        for file in files {
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            let Ok(doc) = roxmltree::Document::parse(&text) else {
                continue;
            };
            for n in doc.root_element().children().filter(|n| n.is_element()) {
                if let Some(key) = n.attribute("Id") {
                    let patch = n.attribute("Modify").is_some();
                    mine.insert((n.tag_name().name().to_string(), key.to_string(), patch));
                }
            }
        }
        // A mod both defining and patching an Id counts once, as a definition.
        let mut last: Option<(String, String)> = None;
        for (kind, key, patch) in mine {
            if last.as_ref() == Some(&(kind.clone(), key.clone())) {
                continue;
            }
            last = Some((kind.clone(), key.clone()));
            seen.entry((kind, key)).or_default().push(Touch {
                id: id.clone(),
                patch,
            });
        }
    }
    seen.into_iter()
        .filter(|(_, touches)| touches.len() > 1)
        .map(|((kind, id), mods)| Clash { kind, id, mods })
        .collect()
}

fn xml_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            xml_files(&p, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("xml")) {
            out.push(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_mods_on_one_id_clash_in_load_order() {
        let root = std::env::temp_dir().join(format!("ksamods-clash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |m: &str, xml: &str| {
            let dir = root.join(m).join("Data");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("Assets.xml"), xml).unwrap();
            root.join(m)
        };
        let a = write(
            "A",
            r#"<Assets><Part Id="Tank" /><Part Id="OnlyA" /><Texture Id="Tex" /></Assets>"#,
        );
        let b = write(
            "B",
            r#"<Assets><Part Id="Tank" Modify="Patch" /><Part Id="Tank" /></Assets>"#,
        );
        let c = write("C", r#"<Assets><Part Id="Tank" Modify="Patch" /></Assets>"#);
        let mods = [("A".into(), a), ("B".into(), b), ("C".into(), c)];
        let clashes = find(&mods);
        assert_eq!(clashes.len(), 1, "{clashes:?}");
        let clash = &clashes[0];
        assert_eq!((clash.kind.as_str(), clash.id.as_str()), ("Part", "Tank"));
        let order: Vec<_> = clash
            .mods
            .iter()
            .map(|t| (t.id.as_str(), t.patch))
            .collect();
        // B defines it as well as patching it: counted as a definition.
        assert_eq!(order, [("A", false), ("B", false), ("C", true)]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
