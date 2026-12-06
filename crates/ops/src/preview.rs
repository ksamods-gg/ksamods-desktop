//! The 3D vehicle preview's data (M13): a vehicle built from the player's
//! own game install and the instance's mods. Nothing of the game ships
//! with ksamods; it is read where it is.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use ksamods_core::model::Release;
pub use ksamods_game::model::{Library, Mat4, Model, mul};
use ksamods_store::user_data::{self, Kind};

use crate::mods::{Unpack, fetch_one, target};
use crate::{Error, env};

/// The folders whose XML defines parts: the game's `Content/*` and the
/// instance's mods.
fn content(instance: &ksamods_store::instance::Instance) -> Result<Vec<std::path::PathBuf>, Error> {
    let (settings, _) = env::load_settings()?;
    let game = env::game(&settings).ok_or(Error::NoGame)?;
    let mut folders: Vec<_> = std::fs::read_dir(game.dir.join("Content"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    folders.extend(
        std::fs::read_dir(instance.dir.join("mods"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir()),
    );
    Ok(folders)
}

/// Each content folder with its modified time: what a parts library was
/// read from. A mod added, removed or updated changes it.
type Key = Vec<(PathBuf, Option<SystemTime>)>;

fn key(folders: &[PathBuf]) -> Key {
    folders
        .iter()
        .map(|f| {
            (
                f.clone(),
                std::fs::metadata(f).and_then(|m| m.modified()).ok(),
            )
        })
        .collect()
}

/// The last parts library read, so the next vehicle of the same instance
/// skips reading the game's XML again.
static LIBRARY: Mutex<Option<(Key, Arc<Library>)>> = Mutex::new(None);

// ponytail: a folder's time changes when its own entries do, not when a file
// deep inside is edited in place; restart the app after hand-editing a mod.
fn library(folders: &[PathBuf]) -> Arc<Library> {
    let key = key(folders);
    // Held while reading, so previews started together read it once.
    let mut cached = LIBRARY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((k, lib)) = cached.as_ref()
        && *k == key
    {
        return lib.clone();
    }
    let lib = Arc::new(Library::load(folders));
    *cached = Some((key, lib.clone()));
    lib
}

/// The instance's vehicle `name`: its file and that file's folder.
fn vehicle_xml(
    instance: Option<&str>,
    name: &str,
) -> Result<(ksamods_store::instance::Instance, String), Error> {
    let t = target(instance, false, &|_| {})?;
    let entry = user_data::find(&t.instance.dir, Kind::Vehicle, name)?;
    let file = entry.dir.join(Kind::Vehicle.file());
    let xml = std::fs::read_to_string(&file).map_err(ksamods_store::Error::io(&file))?;
    Ok((t.instance, xml))
}

/// The instance's vehicle `name`, ready to draw.
pub fn vehicle(instance: Option<&str>, name: &str) -> Result<Model, Error> {
    let (instance, xml) = vehicle_xml(instance, name)?;
    from_xml(&instance, &xml)
}

/// Changes whenever the vehicle or the parts it's drawn from do: names a
/// cached picture of it.
pub fn vehicle_hash(instance: Option<&str>, name: &str) -> Result<u64, Error> {
    let (instance, xml) = vehicle_xml(instance, name)?;
    let mut h = DefaultHasher::new();
    xml.hash(&mut h);
    key(&content(&instance)?).hash(&mut h);
    Ok(h.finish())
}

/// A listed vehicle's model, before installing it: its release is
/// downloaded to a scratch folder, read, and removed again.
pub fn listed(instance: Option<&str>, id: &str, release: &Release) -> Result<Model, Error> {
    let t = target(instance, false, &|_| {})?;
    let dir = t.library.store_dir().join(".user-data").join("preview");
    let agent = ksamods_index::download::agent();
    let file = Kind::Vehicle.file();
    let fetched = fetch_one(
        &dir,
        &agent,
        id,
        release,
        Unpack::UserData { file },
        &|_| {},
    );
    let xml = fetched
        .map_err(|e| Error::Fetch(vec![e]))
        .and_then(|(staged, _)| {
            let path = staged.join(file);
            std::fs::read_to_string(&path)
                .map_err(|e| Error::Store(ksamods_store::Error::io(&path)(e)))
        });
    let _ = std::fs::remove_dir_all(&dir);
    from_xml(&t.instance, &xml?)
}

/// A vehicle file's model, with the parts of `instance` (and the game).
pub fn from_xml(instance: &ksamods_store::instance::Instance, xml: &str) -> Result<Model, Error> {
    library(&content(instance)?).build(xml).map_err(|message| {
        Error::Store(ksamods_store::Error::Invalid {
            path: "vehicle.xml".into(),
            message,
        })
    })
}
