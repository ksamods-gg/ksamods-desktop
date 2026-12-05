//! Mod packs (RFC 0031, 0080): a new instance from a pack, and moving an
//! instance to another version of its pack.

use std::collections::BTreeMap;

use ksamods_core::model::{Index, Pack, PackVersion};
use ksamods_core::resolve::{self, Context, Plan};

use crate::mods::{self, Target};
use crate::{Error, Event, OnEvent, env, instances};

/// The pack `id` at `version`, or at its newest version that isn't retracted.
pub fn find<'a>(
    index: &'a Index,
    id: &str,
    version: Option<&str>,
) -> Result<(&'a Pack, &'a PackVersion), Error> {
    let pack = index
        .pack(id)
        .filter(|p| !p.is_delisted())
        .ok_or_else(|| Error::NoPack(id.to_string()))?;
    let found = match version {
        Some(v) => pack.version(v),
        None => pack.newest(),
    };
    found
        .map(|v| (pack, v))
        .ok_or_else(|| Error::NoPackVersion {
            id: pack.id.clone(),
            version: version.map(str::to_string),
        })
}

/// What installing `pack` into a new, empty instance does. Creates nothing.
pub fn plan_new(index: &Index, pack: &PackVersion, on: OnEvent) -> Result<Plan, Error> {
    let (settings, _) = env::load_settings()?;
    let game = env::game(&settings);
    if game.is_none() {
        on(Event::NoGame);
    }
    let installed = BTreeMap::new();
    let ctx = Context {
        index,
        installed: &installed,
        channel: settings.channel,
        game_revision: game.and_then(|g| g.version).map(|v| v.revision),
        os: std::env::consts::OS,
    };
    Ok(resolve::pack(&ctx, pack))
}

/// Creates the instance `name` and installs `pack` into it. The pack is
/// recorded first, so when an install fails the instance stays and
/// `pack update` finishes it. Returns the instance's name as stored.
pub fn install_new(
    index: &Index,
    pack: &PackVersion,
    name: &str,
    on: OnEvent,
) -> Result<String, Error> {
    let (instance, _) = instances::create(name)?;
    let mut target = mods::target(Some(&instance.name), true, on)?;
    target.record_pack(pack)?;
    let plan = target.plan_pack(index, pack);
    if !plan.can_run() {
        return Err(Error::Blocked(plan.blockers));
    }
    target.run(index, &plan, on)?;
    Ok(instance.name)
}

/// The instance's pack at `version`, or at its newest version.
pub fn for_update<'a>(
    target: &Target,
    index: &'a Index,
    version: Option<&str>,
) -> Result<&'a PackVersion, Error> {
    let pack = target
        .instance
        .file
        .pack
        .as_ref()
        .ok_or_else(|| Error::NotFromPack(target.instance.name.clone()))?;
    find(index, &pack.id, version).map(|(_, v)| v)
}
