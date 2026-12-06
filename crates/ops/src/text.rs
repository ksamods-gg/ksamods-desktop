//! What errors, plans and events say, in the user's language: shared so the
//! CLI and the app word things the same way. Each text says what happened
//! and, where there's something to do, what to do next.

use ksamods_core::loader::Problem;
use ksamods_core::model::{ContentType, DependencyKind};
use ksamods_core::names::NameProblem;
use ksamods_core::resolve::{Blocker, Extra, Note, Range, Step, Why};
use rust_i18n::t;

use crate::launch::Outcome;
use crate::{Error, Event, FetchError, size_text};

pub fn index_error(error: &ksamods_index::Error) -> String {
    use ksamods_index::Error as E;
    match error {
        E::Network { url, message } => t!("index.err_network", url = url, message = message),
        E::Status { url, status } => t!("index.err_status", url = url, status = status),
        E::Io { path, source } => t!("index.err_io", path = path.display(), error = source),
        E::Invalid(message) => t!("index.err_invalid", message = message),
        E::UnsupportedSnapshot(version) => t!("index.err_snapshot", version = version),
        E::NoCache => t!("index.err_no_cache"),
        E::Checksum {
            url,
            expected,
            actual,
        } => t!(
            "index.err_checksum",
            url = url,
            expected = expected,
            actual = actual
        ),
    }
    .to_string()
}

pub fn store_error(error: &ksamods_store::Error) -> String {
    use ksamods_store::Error as E;
    match error {
        E::Io { path, source } => t!("store.err_io", path = path.display(), error = source),
        E::Invalid { path, message } => t!(
            "store.err_invalid",
            path = path.display(),
            message = message
        ),
        E::NewerFormat { path, .. } => t!("store.err_newer", path = path.display()),
        E::Locked { path } => t!("store.err_locked", path = path.display()),
        E::Name(problem) => name_problem(problem).into(),
        E::InstanceExists(name) => t!("store.err_exists", name = name),
        E::NoInstance(name) => t!("store.err_no_instance", name = name),
        E::NoUserData { save: true, name } => t!("store.err_no_save", name = name),
        E::NoUserData { save: false, name } => t!("store.err_no_vehicle", name = name),
        E::UserDataExists(name) => t!("store.err_user_data_exists", name = name),
        E::NoPreset(name) => t!("store.err_no_preset", name = name),
        E::PresetExists(name) => t!("store.err_preset_exists", name = name),
        E::NoProfile(name) => t!("store.err_no_profile", name = name),
        E::ProfileExists(name) => t!("store.err_profile_exists", name = name),
        E::InsideSharedProfile { library, profile } => t!(
            "store.err_inside_profile",
            library = library.display(),
            profile = profile.display()
        ),
        E::Unmanaged { path } => t!("store.err_unmanaged", path = path.display()),
        E::BadMoveTarget { to } => t!("store.err_bad_move", to = to.display()),
    }
    .to_string()
}

pub fn name_problem(problem: &NameProblem) -> String {
    match problem {
        NameProblem::Empty => t!("name.empty"),
        NameProblem::TooLong { max } => t!("name.too_long", max = max),
        NameProblem::Character(c) if c.is_control() => t!("name.character", c = c.escape_debug()),
        NameProblem::Character(c) => t!("name.character", c = c),
        NameProblem::EdgeSpaceOrDot => t!("name.edge"),
        NameProblem::Reserved => t!("name.reserved"),
        NameProblem::NotInGame(c) => t!("name.not_in_game", c = c),
        NameProblem::DoubleSpace => t!("name.double_space"),
    }
    .to_string()
}

pub fn loader_problem(p: &Problem) -> String {
    match p {
        Problem::TwoLoaders { a, a_by, b, b_by } => {
            t!("launch.two_loaders", a = a, a_by = a_by, b = b, b_by = b_by)
        }
        Problem::NotInIndex { id } if id.is_empty() => t!("launch.no_loader_listed"),
        Problem::NotInIndex { id } => t!("launch.loader_not_in_index", id = id),
        Problem::NoRelease { id, range } => t!(
            "launch.no_loader_release",
            id = id,
            min = range.min.as_deref().unwrap_or("-"),
            max = range.max.as_deref().unwrap_or("-")
        ),
        Problem::Undescribed { id } => t!("launch.undescribed", id = id),
        Problem::NoInstanceSupport { id } => t!("launch.no_instance_support", id = id),
    }
    .to_string()
}

/// One line per failed download first, when there are several.
pub fn error(error: &Error) -> String {
    match error {
        Error::NoAppDir(error) => t!("error.no_app_dir", error = error).to_string(),
        Error::Index(e) => index_error(e),
        Error::Store(e) => store_error(e),
        Error::NoActiveInstance => t!("instance.none_active").to_string(),
        Error::NotInstalled(id) => t!("plan.b_not_installed", id = id).to_string(),
        Error::NoGame => t!("launch.no_game").to_string(),
        Error::NoProfile => t!("instance.no_profile").to_string(),
        Error::NoSettings(name) => t!("instance.no_settings", name = name).to_string(),
        Error::NoBackup(name) => t!("backup.none_named", name = name).to_string(),
        Error::Fetch(failures) => {
            let mut lines: Vec<String> = failures
                .iter()
                .map(|f| {
                    match f {
                        FetchError::Download { id, error } => {
                            t!("plan.download_failed", id = id, reason = index_error(error))
                        }
                        FetchError::Unpack { id, error } => {
                            t!("plan.unpack_failed", id = id, reason = store_error(error))
                        }
                    }
                    .to_string()
                })
                .collect();
            lines.push(t!("plan.fetch_failed").to_string());
            lines.join("\n")
        }
        Error::Loader(problem) => loader_problem(problem),
        Error::Launch { loader, error } => {
            t!("launch.err_prepare", id = loader, reason = error).to_string()
        }
        Error::Running(name) => t!("launch.running", name = name).to_string(),
        Error::NoPack(id) => t!("pack.err_none", id = id).to_string(),
        Error::NoPackVersion {
            id,
            version: Some(v),
        } => t!("pack.err_no_version", id = id, version = v).to_string(),
        Error::NoPackVersion { id, version: None } => {
            t!("pack.err_all_retracted", id = id).to_string()
        }
        Error::NotFromPack(name) => t!("pack.err_not_from_pack", name = name).to_string(),
        Error::NoListing(id) => t!("shared.err_no_listing", id = id).to_string(),
        Error::NotSignedIn => t!("share.err_signed_out").to_string(),
        Error::Host { code, message } => match code.as_str() {
            "expired_token" | "access_denied" => t!("share.sign_in_expired").to_string(),
            _ => t!("share.err_host", message = message).to_string(),
        },
        Error::Blocked(blockers) => {
            let mut lines: Vec<String> = blockers.iter().map(blocker).collect();
            lines.push(t!("plan.blocked").to_string());
            lines.join(
                "
",
            )
        }
    }
}

/// What an event says, and whether it's a warning. `None` for events that
/// say nothing on their own.
pub fn event(event: &Event) -> Option<(String, bool)> {
    let (text, warning) = match event {
        Event::Downloading { id, version, size } => (
            t!(
                "plan.downloading",
                id = id,
                version = version,
                size = size_text(*size)
            ),
            false,
        ),
        Event::Downloaded { .. } | Event::Progress { .. } | Event::Started { .. } => {
            return None;
        }
        Event::IndexStale(reason) => (t!("index.stale", reason = reason), true),
        Event::NoGame => (t!("plan.no_game"), true),
        Event::BackedUp { name } => (t!("backup.made", name = name), false),
        Event::LoaderPinned { id, version } => (
            t!("launch.loader_pinned", id = id, version = version),
            false,
        ),
        Event::Settled { minutes } => (t!("launch.settled", minutes = minutes), false),
        Event::BrokeOut { id, instances } => (
            t!(
                "launch.broke_out",
                id = id,
                instances = instances.join(", ")
            ),
            false,
        ),
        Event::BreakOutFailed { id, error } => {
            (t!("launch.break_out_failed", id = id, reason = error), true)
        }
    };
    Some((text.to_string(), warning))
}

pub fn why(why: &Why) -> String {
    match why {
        Why::Requested => String::new(),
        Why::RequiredBy(by) => t!("plan.why_required", by = by).to_string(),
        Why::RecommendedBy(by) => t!("plan.why_recommended", by = by).to_string(),
        Why::ChosenFor(by) => t!("plan.why_chosen", by = by).to_string(),
        Why::ConflictsWith(by) => t!("plan.why_conflict", by = by).to_string(),
        Why::Pack(by) => t!("plan.why_pack", by = by).to_string(),
    }
}

pub fn range(range: &Range) -> String {
    match (&range.min, &range.max) {
        (Some(min), Some(max)) if min == max => min.clone(),
        (Some(min), Some(max)) => format!("{min} – {max}"),
        (Some(min), None) => format!(">= {min}"),
        (None, Some(max)) => format!("<= {max}"),
        (None, None) => t!("plan.any_version").to_string(),
    }
}

/// A plan step and why it's there.
pub fn step(step: &Step) -> String {
    let (what, reason) = match step {
        Step::Install {
            id,
            version,
            replaces: Some(old),
            why: w,
        } => (
            t!("plan.update", id = id, from = old, to = version).to_string(),
            w,
        ),
        Step::Install {
            id,
            version,
            replaces: None,
            why: w,
        } => (format!("{id} {version}"), w),
        Step::Remove {
            id,
            version,
            why: w,
        } => (t!("plan.remove", id = id, version = version).to_string(), w),
    };
    format!("{what}  {}", why(reason)).trim_end().to_string()
}

pub fn note(note: &Note) -> String {
    match note {
        Note::AlreadyInstalled { id, version } => {
            t!("plan.note_installed", id = id, version = version)
        }
        Note::CompatUnknown { id, version } => {
            t!("plan.note_compat_unknown", id = id, version = version)
        }
        Note::OsUntested { id, version, os } => t!(
            "plan.note_os",
            id = id,
            version = version,
            os = os.join(", "),
            this = std::env::consts::OS
        ),
        Note::Deprecated {
            id,
            superseded_by: Some(by),
        } => t!("plan.note_deprecated_by", id = id, by = by),
        Note::Deprecated {
            id,
            superseded_by: None,
        } => t!("plan.note_deprecated", id = id),
        Note::NotInIndex { id, needed_by } => {
            t!("plan.note_not_in_index", id = id, by = needed_by)
        }
        Note::NeedsLoader { id, loader, min } => {
            t!("plan.note_loader", id = id, loader = loader, min = min)
        }
        Note::Yanked {
            id,
            version,
            reason,
        } => t!(
            "plan.note_yanked",
            id = id,
            version = version,
            reason = reason.as_deref().unwrap_or("-")
        ),
        Note::KeptOutOfPack {
            id,
            version,
            pack_version,
        } => t!(
            "plan.note_kept_out_of_pack",
            id = id,
            version = version,
            pack_version = pack_version
        ),
        Note::KeptNeeded { id, by } => t!("plan.note_kept_needed", id = id, by = by),
        Note::PackRetracted { id, version } => {
            t!("plan.note_pack_retracted", id = id, version = version)
        }
        Note::UpToDate { id, version } => t!("plan.note_up_to_date", id = id, version = version),
        Note::PinnedKept {
            id,
            version,
            newest,
        } => t!(
            "plan.note_pinned_kept",
            id = id,
            version = version,
            newest = newest
        ),
        Note::HeldBack {
            id,
            newest,
            by,
            range: r,
        } => t!(
            "plan.note_held_back",
            id = id,
            newest = newest,
            by = by,
            range = range(r)
        ),
    }
    .to_string()
}

/// "MyMod  (recommended by Other)".
pub fn extra(e: &Extra) -> String {
    let kind = match e.kind {
        DependencyKind::Optional => t!("plan.kind_optional"),
        DependencyKind::Suggests => t!("plan.kind_suggests"),
        _ => t!("plan.kind_recommends"),
    };
    format!("{}  ({kind} {})", e.id, e.of)
}

pub fn blocker(b: &Blocker) -> String {
    match b {
        Blocker::NotFound { id } => t!("plan.b_not_found", id = id),
        Blocker::NotInstalled { id } => t!("plan.b_not_installed", id = id),
        Blocker::NotAMod { id, kind } => match kind {
            ContentType::ModLoader => t!("plan.b_loader", id = id),
            ContentType::Modpack => t!("plan.b_pack", id = id),
            _ => t!("plan.b_unknown_type", id = id),
        },
        Blocker::UnsupportedLayout { id, version } => {
            t!("plan.b_layout", id = id, version = version)
        }
        Blocker::NoSuchVersion { id, version } => {
            t!("plan.b_no_version", id = id, version = version)
        }
        Blocker::NoRelease {
            id,
            channel,
            incompatible: true,
        } => t!("plan.b_none_compatible", id = id, channel = channel),
        Blocker::NoRelease {
            id,
            channel,
            incompatible: false,
        } => t!("plan.b_none_on_channel", id = id, channel = channel),
        Blocker::Incompatible { id, version } => {
            t!("plan.b_incompatible", id = id, version = version)
        }
        Blocker::Unavailable { id, version } => {
            t!("plan.b_unavailable", id = id, version = version)
        }
        Blocker::Unsatisfied {
            id,
            version,
            needed_by,
            range: r,
        } => t!(
            "plan.b_unsatisfied",
            id = id,
            version = version,
            by = needed_by,
            range = range(r)
        ),
        Blocker::Pinned {
            id,
            version,
            needed_by,
            range: r,
        } if needed_by.is_empty() => t!(
            "plan.b_pinned_asked",
            id = id,
            version = version,
            range = range(r)
        ),
        Blocker::Pinned {
            id,
            version,
            needed_by,
            range: r,
        } => t!(
            "plan.b_pinned",
            id = id,
            version = version,
            by = needed_by,
            range = range(r)
        ),
        Blocker::Conflict {
            id,
            version,
            with,
            with_version,
        } => t!(
            "plan.b_conflict",
            id = id,
            version = version,
            with = with,
            with_version = with_version
        ),
        Blocker::NeededBy { id, by } => t!("plan.b_needed_by", id = id, by = by),
    }
    .to_string()
}

/// What went wrong in a session that [`Outcome::failed`], from what the logs
/// show, and where to look. One line per entry, indented as a block.
pub fn outcome(o: &Outcome) -> Vec<String> {
    let report = &o.report;
    let mut lines = Vec::new();
    if !report.game_started {
        lines.push(t!("launch.never_started").to_string());
        let text = std::fs::read_to_string(&o.output).unwrap_or_default();
        let output: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        for line in &output[output.len().saturating_sub(10)..] {
            lines.push(format!("    {line}"));
        }
    } else if report.crashed || !o.exit_ok {
        lines.push(t!("launch.crashed").to_string());
    }
    for s in &report.suspects {
        lines.push(format!(
            "  {}",
            t!("launch.suspect", id = s.id, line = s.line)
        ));
    }
    if !report.suspects.is_empty() {
        lines.push(format!("  {}", t!("launch.suspect_hint")));
    }
    for e in &report.errors {
        lines.push(format!("    {e}"));
    }
    lines.push(t!("launch.logs", path = o.output.display()).to_string());
    for log in &report.game_logs {
        lines.push(format!("  {}", log.display()));
    }
    lines
}
