//! What a session left in the instance's `Logs/` folder.
//!
//! The game writes `KittenSpaceAgency.<start>.<pid>.log` per session and,
//! when a session ends abnormally, a `….abnormal-exit.log` with its last
//! lines; mods often keep their own `<mod id>….log` there too. A mod is named
//! only when a failure line spells out its id: a namespace in a stack trace
//! isn't a mod id (research/mod-crash-report.md).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Serialize;

/// The game's log folder inside a profile (`Constants.LogsFolderPath`).
pub const DIR: &str = "Logs";
const GAME_LOG: &str = "KittenSpaceAgency.";
const ABNORMAL: &str = ".abnormal-exit.log";

#[derive(Debug, Default, Serialize)]
pub struct Report {
    /// The game wrote a log, so it got past the loader.
    pub game_started: bool,
    /// The game recorded an abnormal exit.
    pub crashed: bool,
    /// This session's game logs, the crash log first.
    pub game_logs: Vec<PathBuf>,
    /// Installed mods a failure line names, with that line.
    pub suspects: Vec<Suspect>,
    /// Error and exception lines from the crash log, for context.
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Suspect {
    pub id: String,
    pub line: String,
    pub file: PathBuf,
}

/// Logs modified at or after `since`, newest first.
fn session_files(logs: &Path, since: SystemTime) -> Vec<(PathBuf, SystemTime)> {
    let mut files: Vec<(PathBuf, SystemTime)> = fs::read_dir(logs)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let modified = e.metadata().ok()?.modified().ok()?;
            (e.path().is_file() && modified >= since).then(|| (e.path(), modified))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.1));
    files
}

fn name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// When the game last wrote its log after `since`: the end of a session
/// nobody watched (PLAN.md M4, playtime).
pub fn last_activity(instance_root: &Path, since: SystemTime) -> Option<SystemTime> {
    session_files(&instance_root.join(DIR), since)
        .into_iter()
        .find(|(p, _)| name(p).starts_with(GAME_LOG))
        .map(|(_, t)| t)
}

/// Reads the session that started at `since`. `loader_output` is the file
/// the loader's console went to; `mod_ids` are the instance's mods.
pub fn read(
    instance_root: &Path,
    since: SystemTime,
    loader_output: &Path,
    mod_ids: &[&str],
) -> Report {
    let files = session_files(&instance_root.join(DIR), since);
    let mut report = Report::default();
    for (path, _) in &files {
        let n = name(path);
        // A `previous-crash` log written now is about an earlier session.
        if n.starts_with(GAME_LOG) && !n.contains("previous-crash") {
            report.game_started = true;
            if n.ends_with(ABNORMAL) {
                report.crashed = true;
                report.game_logs.insert(0, path.clone());
            } else {
                report.game_logs.push(path.clone());
            }
        }
    }

    // Where failure lines naming a mod can be: the loader's console, the
    // crash log, and the mods' own logs.
    let mut sources: Vec<&Path> = vec![loader_output];
    sources.extend(
        report
            .game_logs
            .iter()
            .filter(|p| name(p).ends_with(ABNORMAL))
            .map(PathBuf::as_path),
    );
    // A mod's own log is `<id>.log` or `<id>.<stamp>.log`.
    let owner = |p: &Path| {
        let n = name(p).to_lowercase();
        mod_ids
            .iter()
            .copied()
            .find(|id| n.starts_with(&format!("{}.", id.to_lowercase())))
    };
    sources.extend(
        files
            .iter()
            .map(|(p, _)| p.as_path())
            .filter(|p| owner(p).is_some()),
    );
    for file in sources {
        let owned_by = owner(file).filter(|_| !name(file).starts_with(GAME_LOG));
        let Ok(text) = fs::read_to_string(file) else {
            continue;
        };
        let is_crash_log = name(file).ends_with(ABNORMAL);
        for line in text.lines().map(str::trim) {
            let lower = line.to_lowercase();
            let failure = ["fail", "error", "exception", "could not", "couldn't"]
                .iter()
                .any(|w| lower.contains(w));
            if !failure {
                continue;
            }
            if is_crash_log && report.errors.len() < 5 && !report.errors.iter().any(|e| e == line) {
                report.errors.push(line.to_string());
            }
            for id in mod_ids {
                let named = mentions(line, id) || owned_by == Some(*id);
                if named && !report.suspects.iter().any(|s| s.id == *id) {
                    report.suspects.push(Suspect {
                        id: id.to_string(),
                        line: line.to_string(),
                        file: file.to_path_buf(),
                    });
                }
            }
        }
    }
    report
}

/// `id` appears in `line` as a whole word (ids compare case-insensitively).
fn mentions(line: &str, id: &str) -> bool {
    let (line, id) = (line.to_lowercase(), id.to_lowercase());
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-');
    line.match_indices(&id).any(|(at, _)| {
        !word(line[..at].chars().next_back()) && !word(line[at + id.len()..].chars().next())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn finds_the_crash_and_the_mods_failure_lines_name() {
        let root = std::env::temp_dir().join(format!("ksamods-logs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let logs = root.join(DIR);
        fs::create_dir_all(&logs).unwrap();
        let since = SystemTime::now() - Duration::from_secs(5);
        let loader = root.join("loader.log");
        fs::write(&loader, "StarMap warning: 'StarMap - Failed to initialize mod: KSAero from manifest'\nLoaded mod: KSAeroExtra\n").unwrap();
        fs::write(
            logs.join("KittenSpaceAgency.261204-155650.6360.log"),
            "began\n",
        )
        .unwrap();
        fs::write(
            logs.join("KittenSpaceAgency.261204-155650.6360.20261204_155806.abnormal-exit.log"),
            "System.NullReferenceException: Object reference not set\n   at Foo.Bar()\n",
        )
        .unwrap();
        fs::write(
            logs.join("KSAMultiplayer.log"),
            "16:51 ERROR could not patch after X\n",
        )
        .unwrap();

        let r = read(&root, since, &loader, &["KSAero", "KSAMultiplayer", "Foo"]);
        assert!(r.game_started && r.crashed);
        assert!(name(&r.game_logs[0]).ends_with(ABNORMAL));
        let ids: Vec<_> = r.suspects.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            ["KSAero", "KSAMultiplayer"],
            "a namespace in a stack trace isn't a mod id"
        );
        assert_eq!(
            r.errors,
            ["System.NullReferenceException: Object reference not set"]
        );
        assert!(last_activity(&root, since).is_some());
        assert!(
            !read(
                &root,
                SystemTime::now() + Duration::from_secs(60),
                &loader,
                &[]
            )
            .game_started
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn whole_words_only() {
        assert!(mentions("Failed to load mod: ksaero after", "KSAero"));
        assert!(!mentions("Failed to load mod: KSAeroExtra", "KSAero"));
        assert!(mentions("error in Oxidizer.StarMap.", "Oxidizer.StarMap"));
    }
}
