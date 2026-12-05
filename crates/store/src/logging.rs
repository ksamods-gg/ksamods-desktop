use std::backtrace::Backtrace;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

const KEEP_DAYS: usize = 7;
const CRASH_MARKER: &str = "last-crash.txt";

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
        let backtrace = Backtrace::force_capture();
        tracing::error!("panic: {info}\n{backtrace}");
        let _ = fs::write(&marker, info.to_string());
        default_hook(info);
    }));
    Ok(())
}

/// The message of the last crash, if the previous run crashed. Removes the
/// marker so it's reported once.
pub fn take_last_crash(logs_dir: &Path) -> Option<String> {
    let marker: PathBuf = logs_dir.join(CRASH_MARKER);
    let message = fs::read_to_string(&marker).ok()?;
    let _ = fs::remove_file(&marker);
    Some(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_marker_is_reported_once() {
        let dir = std::env::temp_dir().join(format!("ksamods-crash-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(CRASH_MARKER), "boom").unwrap();

        assert_eq!(take_last_crash(&dir).as_deref(), Some("boom"));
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
        assert!(
            take_last_crash(&dir)
                .unwrap()
                .contains("deliberate test panic")
        );

        let _ = std::panic::take_hook();
        fs::remove_dir_all(&dir).unwrap();
    }
}
