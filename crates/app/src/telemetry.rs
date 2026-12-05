//! Opt-in usage stats and crash reports, sent as Umami custom events to
//! the self-hosted Umami (PLAN.md M5). No cookies, no ids of our own, nothing
//! personal: the event name, the app version, the OS, and for an install the
//! mod's public id; for a crash its location, a scrubbed message and a
//! fingerprint. The website id comes from the build (`KSAMODS_UMAMI_ID`), so
//! a build without it sends nothing.

use gpui_kit::*;
use ksamods_ops::ksamods_store::logging::Crash;
use serde_json::{Value, json};

use crate::prefs;

const ENDPOINT: &str = "https://insights.ksamods.gg/api/send";
const HOSTNAME: &str = "desktop.ksamods.gg";
const WEBSITE: Option<&str> = option_env!("KSAMODS_UMAMI_ID");
/// Crash messages are cut to this many characters.
const MESSAGE_MAX: usize = 200;

/// Whether this build can send anything at all.
pub fn available() -> bool {
    WEBSITE.is_some_and(|w| !w.is_empty())
}

pub fn usage_on(cx: &App) -> bool {
    available() && prefs::get(cx).usage_stats
}

fn base() -> serde_json::Map<String, Value> {
    let mut data = serde_json::Map::new();
    data.insert("version".into(), env!("CARGO_PKG_VERSION").into());
    data.insert("os".into(), std::env::consts::OS.into());
    data
}

/// Umami tells browsers from bots by the user agent, so it gets a plain
/// browser-style one naming the OS family and the app, nothing more.
fn user_agent() -> String {
    let platform = match std::env::consts::OS {
        "windows" => "Windows NT 10.0; Win64; x64",
        "macos" => "Macintosh; Intel Mac OS X 10_15_7",
        _ => "X11; Linux x86_64",
    };
    format!(
        "Mozilla/5.0 ({platform}) ksamods-desktop/{}",
        env!("CARGO_PKG_VERSION")
    )
}

/// Sends one event. Blocks, so call it off the UI thread. Failures are only
/// logged: stats never get in the user's way.
pub fn post(name: &str, extra: &[(&str, &str)]) {
    if let Some(website) = WEBSITE.filter(|w| !w.is_empty()) {
        post_to(ENDPOINT, website, name, extra);
    }
}

fn post_to(endpoint: &str, website: &str, name: &str, extra: &[(&str, &str)]) {
    let mut data = base();
    for (k, v) in extra {
        data.insert((*k).into(), (*v).into());
    }
    let body = json!({
        "type": "event",
        "payload": {
            "website": website,
            "hostname": HOSTNAME,
            "url": "/",
            "title": "ksamods-desktop",
            "language": "en",
            "name": name,
            "data": data,
        }
    });
    let result = ksamods_ops::ksamods_index::agent()
        .post(endpoint)
        .header("User-Agent", user_agent())
        .header("Content-Type", "application/json")
        .send(body.to_string());
    match result {
        Ok(_) => tracing::info!(event = name, "sent usage event"),
        Err(error) => tracing::warn!(%error, event = name, "usage event not sent"),
    }
}

/// `app_started`, if the user allowed usage stats.
pub fn app_started(cx: &App) {
    if usage_on(cx) {
        cx.background_spawn(async { post("app_started", &[]) })
            .detach();
    }
}

/// The previous run's crash, if the user allowed crash reports.
pub fn crash(crash: &Crash, cx: &App) {
    if !(available() && prefs::get(cx).crash_reports) {
        return;
    }
    let location = scrub(&crash.location);
    let message = scrub(&crash.message);
    let fingerprint = crash.fingerprint.clone();
    cx.background_spawn(async move {
        post(
            "crash",
            &[
                ("location", &location),
                ("message", &message),
                ("fingerprint", &fingerprint),
            ],
        )
    })
    .detach();
}

/// Removes the user's home folder and name, then shortens.
fn scrub(text: &str) -> String {
    let mut text = text.to_string();
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME"));
    if let Ok(home) = home.as_deref()
        && !home.is_empty()
    {
        text = text
            .replace(home, "~")
            .replace(&home.replace('\\', "/"), "~");
    }
    let user = std::env::var("USERNAME").or_else(|_| std::env::var("USER"));
    if let Ok(user) = user.as_deref()
        && user.len() > 1
    {
        text = text.replace(user, "***");
    }
    match text.char_indices().nth(MESSAGE_MAX) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::{post_to, scrub};
    use std::io::{BufRead, BufReader, Read, Write};

    #[test]
    fn posts_an_umami_event() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/api/send", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut head = Vec::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") {
                    length = v.trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
                head.push(line);
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            reader
                .get_mut()
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n")
                .unwrap();
            (head, body)
        });
        post_to(&url, "site-id", "mod_installed", &[("mod", "DarkSky")]);
        let (head, body) = server.join().unwrap();
        assert!(head[0].starts_with("POST /api/send"));
        assert!(
            head.iter()
                .any(|h| h.to_lowercase().starts_with("user-agent: mozilla/5.0"))
        );
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["type"], "event");
        let p = &body["payload"];
        assert_eq!(p["website"], "site-id");
        assert_eq!(p["hostname"], "desktop.ksamods.gg");
        assert_eq!(p["name"], "mod_installed");
        assert_eq!(p["data"]["mod"], "DarkSky");
        assert_eq!(p["data"]["os"], std::env::consts::OS);
    }

    #[test]
    fn scrub_removes_the_user_and_shortens() {
        let user = std::env::var("USERNAME")
            .or_else(|_| std::env::var("USER"))
            .unwrap_or_default();
        if user.len() > 1 {
            let text = format!("failed at /tmp/{user}/x and C:/Users/{user}/y");
            assert!(!scrub(&text).contains(&user));
        }
        assert_eq!(scrub(&"a".repeat(300)).chars().count(), 201);
    }
}
