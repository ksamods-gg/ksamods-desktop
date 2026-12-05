use std::backtrace::Backtrace;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

const KEEP_DAYS: usize = 7;
const CRASH_MARKER: &str = "last-crash.toml";

/// What the previous run's panic left behind for the next start.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Crash {
    /// `file:line` in our source.
    pub location: String,
    pub message: String,
    /// A short hash of the backtrace's function names, so identical crashes
    /// group together; addresses change every run, names don't.
    pub fingerprint: String,
}

fn fingerprint(backtrace: &str) -> String {
    use std::hash::{Hash, Hasher};
    // `DefaultHasher::new` uses fixed keys, so the hash is stable across runs.
    let mut hasher = std::hash::DefaultHasher::new();
    for line in backtrace.lines().map(str::trim) {
        // Frames read `12: some::function`; `at file:line` lines follow them.
        if let Some((n, name)) = line.split_once(": ")
            && n.chars().all(|c| c.is_ascii_digit())
        {
            name.hash(&mut hasher);
        }
    }
    format!("{:08x}", hasher.finish() as u32)
}

/// Logs to one file per day in `logs_dir`, keeping the last 7, and installs a
/// panic hook that writes the panic to the log and leaves a crash marker.
///
/// `prefix` names the files (`ksamods-desktop.2026-12-05.log`), so the CLI and
/// the app don't write into the same file. The level comes from `RUST_LOG`
/// (default `info`).
pub fn init(logs_dir: &Path, prefix: &str) -> io::Result<()> {
    fs::create_dir_all(logs_dir)?;
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(prefix)
        .filename_suffix("log")
        .max_log_files(KEEP_DAYS)
        .build(logs_dir)
        .map_err(io::Error::other)?;

    // A blocking writer, so a panic is on disk before the process ends.
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_writer(appender)
        .with_ansi(false)
        .init();

    let marker = logs_dir.join(CRASH_MARKER);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let backtrace = Backtrace::force_capture().to_string();
        tracing::error!("panic: {info}\n{backtrace}");
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let crash = Crash {
            location: info
                .location()
                .map(|l| format!("{}:{}", l.file(), l.line()))
                .unwrap_or_default(),
            message,
            fingerprint: fingerprint(&backtrace),
        };
        if let Ok(text) = toml::to_string(&crash) {
            let _ = fs::write(&marker, text);
        }
        default_hook(info);
    }));
    Ok(())
}

/// The last crash, if the previous run crashed. Removes the marker so it's
/// reported once.
pub fn take_last_crash(logs_dir: &Path) -> Option<Crash> {
    let marker: PathBuf = logs_dir.join(CRASH_MARKER);
    let text = fs::read_to_string(&marker).ok()?;
    let _ = fs::remove_file(&marker);
    toml::from_str(&text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_marker_is_reported_once() {
        let dir = std::env::temp_dir().join(format!("ksamods-crash-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let crash = Crash {
            location: "src/main.rs:1".into(),
            message: "boom".into(),
            fingerprint: "0".into(),
        };
        fs::write(dir.join(CRASH_MARKER), toml::to_string(&crash).unwrap()).unwrap();

        assert_eq!(take_last_crash(&dir), Some(crash));
        assert_eq!(take_last_crash(&dir), None);

        fs::remove_dir_all(&dir).unwrap();
    }

    // The only test that calls `init`: it sets the process-wide subscriber and hook.
    #[test]
    fn panic_is_logged_and_marked() {
        let dir = std::env::temp_dir().join(format!("ksamods-panic-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        init(&dir, "test").unwrap();

        let result = std::thread::spawn(|| panic!("deliberate test panic")).join();
        assert!(result.is_err());

        let log = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|ext| ext == "log"))
            .expect("a log file");
        assert!(
            fs::read_to_string(log)
                .unwrap()
                .contains("deliberate test panic")
        );
        let crash = take_last_crash(&dir).unwrap();
        assert_eq!(crash.message, "deliberate test panic");
        assert!(crash.location.contains("logging.rs"), "{}", crash.location);
        assert_eq!(crash.fingerprint.len(), 8);

        let _ = std::panic::take_hook();
        fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod fingerprint_tests {
    #[test]
    fn ignores_addresses_and_paths() {
        let a = "   0: app::boom\n             at C:\\Users\\x\\src\\main.rs:3\n   1: std::rt\n";
        let b = "   0: app::boom\n             at /home/y/src/main.rs:9\n   1: std::rt\n";
        assert_eq!(super::fingerprint(a), super::fingerprint(b));
        assert_ne!(
            super::fingerprint(a),
            super::fingerprint("   0: app::other\n")
        );
    }
}
