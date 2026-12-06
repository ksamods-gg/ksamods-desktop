//! The 3D vehicle preview's data (M13): a vehicle built from the player's
//! own game install and the instance's mods. Nothing of the game ships
//! with ksamods; it is read where it is.

pub use ksamods_game::model::{Library, Mat4, Model, mul};
use ksamods_store::user_data::{self, Kind};

use ksamods_core::model::Release;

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

/// The instance's vehicle `name`, ready to draw.
pub fn vehicle(instance: Option<&str>, name: &str) -> Result<Model, Error> {
    let t = target(instance, false, &|_| {})?;
    let entry = user_data::find(&t.instance.dir, Kind::Vehicle, name)?;
    let file = entry.dir.join(Kind::Vehicle.file());
    let xml = std::fs::read_to_string(&file).map_err(ksamods_store::Error::io(&file))?;
    from_xml(&t.instance, &xml)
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
    let lib = Library::load(&content(instance)?);
    lib.build(xml).map_err(|message| {
        Error::Store(ksamods_store::Error::Invalid {
            path: "vehicle.xml".into(),
            message,
        })
    })
}
