//! ksamods.gg's API for this app (M18 to M22), beside the share host's:
//! ratings, the player's reviews, follows and notifications, instances kept
//! on the account, publishing packs, and anonymous crash hints. Signed in
//! with the share sign-in's token.

use std::collections::BTreeMap;
use std::path::Path;

use ksamods_store::instance::{self, LoaderPin};
use ksamods_store::mod_list::ModList;
use ksamods_store::presets::SETTINGS_FILE;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Error;
use crate::share::{Part, agent, answer, bearer, invalid, multipart, sign_out};

pub const API: &str = "https://ksamods.gg/api/app/v1/";

/// The answer as JSON; a refused token signs out.
fn done(
    url: &str,
    result: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Value, Error> {
    match answer(url, result) {
        Err(Error::Host { code, .. }) if code == "unauthorized" => {
            let _ = sign_out();
            Err(Error::NotSignedIn)
        }
        other => other,
    }
}

fn get(path: &str, signed_in: bool) -> Result<Value, Error> {
    let url = format!("{API}{path}");
    let mut request = agent().get(&url);
    if signed_in {
        request = request.header("Authorization", format!("Bearer {}", bearer()?));
    }
    done(&url, request.call())
}

/// A PUT or POST with a JSON body (or none), signed in unless `anonymous`.
fn send(method: &str, path: &str, body: Option<Value>, anonymous: bool) -> Result<Value, Error> {
    let url = format!("{API}{path}");
    let agent = agent();
    let mut request = match method {
        "PUT" => agent.put(&url),
        _ => agent.post(&url),
    };
    if !anonymous {
        request = request.header("Authorization", format!("Bearer {}", bearer()?));
    }
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    done(
        &url,
        request
            .header("Accept", "application/json")
            .content_type("application/json")
            .send(body.as_bytes()),
    )
}

fn delete(path: &str) -> Result<(), Error> {
    let url = format!("{API}{path}");
    let request = agent()
        .delete(&url)
        .header("Authorization", format!("Bearer {}", bearer()?));
    done(&url, request.call()).map(drop)
}

fn parse<T: serde::de::DeserializeOwned>(path: &str, json: Value) -> Result<T, Error> {
    serde_json::from_value(json).map_err(|e| invalid(&format!("{API}{path}"), &e.to_string()))
}

/// A path segment: ids and names can hold spaces and other characters.
fn segment(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// --- The player (M21) ---

#[derive(Debug, Clone, Deserialize)]
pub struct Me {
    pub name: String,
    /// GitHub is connected with access to public repositories.
    pub can_publish_packs: bool,
}

pub fn me() -> Result<Me, Error> {
    parse("me", get("me", true)?)
}

// --- Ratings (M18) ---

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub struct Rating {
    pub average: f64,
    pub count: u32,
}

/// Every rated mod's average rating, by mod id. No sign-in.
pub fn ratings() -> Result<BTreeMap<String, Rating>, Error> {
    // An empty map comes back as `[]` from PHP.
    match get("ratings", false)? {
        Value::Array(_) => Ok(BTreeMap::new()),
        json => parse("ratings", json),
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Review {
    pub rating: u8,
    #[serde(default)]
    pub body: Option<String>,
}

/// The player's own ratings, by mod id.
pub fn reviews() -> Result<BTreeMap<String, Review>, Error> {
    parse("reviews", get("reviews", true)?)
}

pub fn rate(id: &str, rating: u8, body: Option<&str>) -> Result<Review, Error> {
    let path = format!("reviews/{}", segment(id));
    let json = send(
        "PUT",
        &path,
        Some(json!({ "rating": rating, "body": body })),
        false,
    )?;
    parse(&path, json)
}

pub fn unrate(id: &str) -> Result<(), Error> {
    delete(&format!("reviews/{}", segment(id)))
}

// --- Follows and notifications (M19) ---

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Follow {
    /// `mod`, `vehicle` or `save`.
    pub kind: String,
    pub id: String,
}

pub fn follows() -> Result<Vec<Follow>, Error> {
    parse("follows", get("follows", true)?)
}

pub fn follow(kind: &str, id: &str) -> Result<(), Error> {
    send(
        "PUT",
        &format!("follows/{kind}/{}", segment(id)),
        None,
        false,
    )
    .map(drop)
}

pub fn unfollow(kind: &str, id: &str) -> Result<(), Error> {
    delete(&format!("follows/{kind}/{}", segment(id)))
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Notification {
    pub id: String,
    /// What happened, as the site's bell has it.
    pub data: Value,
    pub read: bool,
    #[serde(default)]
    pub created_at: Option<String>,
    /// Opens it on the site.
    pub url: String,
}

impl Notification {
    /// One line: what it is about and what happened.
    pub fn text(&self) -> String {
        let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let d = &self.data;
        let kind = s(&d["kind"]);
        let subject = s(&d["subject"]["name"]);
        let version = s(&d["version"]);
        let actor = s(&d["actor"]["name"]);
        let module = s(&d["mod"]["name"]);
        match kind.as_str() {
            "release" => rust_i18n::t!("site.n_release", name = subject, version = version).into(),
            _ if !actor.is_empty() => {
                rust_i18n::t!("site.n_comment", who = actor, name = module).into()
            }
            _ if !subject.is_empty() => rust_i18n::t!(
                "site.n_other",
                name = subject,
                what = kind.replace('_', " ")
            )
            .into(),
            _ => kind.replace('_', " "),
        }
    }
}

pub fn notifications() -> Result<Vec<Notification>, Error> {
    parse("notifications", get("notifications", true)?)
}

pub fn read_notifications() -> Result<(), Error> {
    send("POST", "notifications/read", None, false).map(drop)
}

// --- Live notifications ---

/// Where the site's Reverb server is, and the player's private channel.
#[derive(Debug, Clone, Deserialize)]
struct Realtime {
    key: String,
    host: String,
    port: u16,
    scheme: String,
    auth_endpoint: String,
    channel: String,
    event: String,
}

/// One Pusher protocol message; `data` is JSON text inside the JSON.
#[derive(Debug, Deserialize)]
struct Pushed {
    event: String,
    #[serde(default)]
    channel: Option<String>,
    #[serde(default)]
    data: Value,
}

/// Listens on the player's channel and calls `notified` for each new
/// notification, until the connection drops or `stop` says so. Events sent
/// while it isn't listening are lost, so poll after it returns.
pub fn listen(notified: &dyn Fn(), stop: &dyn Fn() -> bool) -> Result<(), Error> {
    let config: Realtime = parse("realtime", get("realtime", true)?)?;
    let ws = if config.scheme == "https" {
        "wss"
    } else {
        "ws"
    };
    let url = format!(
        "{ws}://{}:{}/app/{}?protocol=7&client=ksamods-desktop&version={}",
        config.host,
        config.port,
        config.key,
        env!("CARGO_PKG_VERSION")
    );
    let broken = |e: &dyn std::fmt::Display| invalid(&url, &e.to_string());
    let (mut socket, _) = tungstenite::connect(&url).map_err(|e| broken(&e))?;
    // Wakes the read now and then, to check `stop` and keep the line alive.
    let tick = std::time::Duration::from_secs(30);
    match socket.get_mut() {
        tungstenite::stream::MaybeTlsStream::Plain(s) => s.set_read_timeout(Some(tick)),
        tungstenite::stream::MaybeTlsStream::Rustls(s) => s.sock.set_read_timeout(Some(tick)),
        _ => Ok(()),
    }
    .map_err(|e| broken(&e))?;
    let mut idle = 0;
    loop {
        if stop() {
            let _ = socket.close(None);
            return Ok(());
        }
        let message = match socket.read() {
            Ok(m) => m,
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                // Quiet for a while: the server expects a ping.
                idle += 1;
                if idle % 2 == 0 {
                    let ping = json!({ "event": "pusher:ping", "data": {} });
                    socket
                        .send(ping.to_string().into())
                        .map_err(|e| broken(&e))?;
                }
                continue;
            }
            Err(e) => return Err(broken(&e)),
        };
        idle = 0;
        let tungstenite::Message::Text(text) = message else {
            continue;
        };
        let Ok(pushed) = serde_json::from_str::<Pushed>(&text) else {
            continue;
        };
        let data: Value = match &pushed.data {
            Value::String(inner) => serde_json::from_str(inner).unwrap_or(Value::Null),
            other => other.clone(),
        };
        match pushed.event.as_str() {
            "pusher:connection_established" => {
                let socket_id = data["socket_id"].as_str().unwrap_or_default();
                let auth = authorize(&config, socket_id)?;
                let subscribe = json!({
                    "event": "pusher:subscribe",
                    "data": { "auth": auth, "channel": config.channel },
                });
                socket
                    .send(subscribe.to_string().into())
                    .map_err(|e| broken(&e))?;
            }
            "pusher:ping" => {
                let pong = json!({ "event": "pusher:pong", "data": {} });
                socket
                    .send(pong.to_string().into())
                    .map_err(|e| broken(&e))?;
            }
            "pusher:error" | "pusher:subscription_error" => return Err(broken(&data)),
            "pusher_internal:subscription_succeeded" => {
                tracing::info!(channel = %config.channel, "listening for notifications")
            }
            event
                if event == config.event && pushed.channel.as_deref() == Some(&config.channel) =>
            {
                notified()
            }
            _ => {}
        }
    }
}

/// The signature that lets this socket join the private channel.
fn authorize(config: &Realtime, socket_id: &str) -> Result<String, Error> {
    // The site may give it as a path.
    let url = &match config.auth_endpoint.starts_with('/') {
        true => format!("https://ksamods.gg{}", config.auth_endpoint),
        false => config.auth_endpoint.clone(),
    };
    let body = json!({ "socket_id": socket_id, "channel_name": config.channel });
    let answer = done(
        url,
        agent()
            .post(url)
            .header("Authorization", format!("Bearer {}", bearer()?))
            .header("Accept", "application/json")
            .content_type("application/json")
            .send(body.to_string().as_bytes()),
    )?;
    answer["auth"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| invalid(url, "no auth in the answer"))
}

// --- Instances kept on the account (M20) ---

/// What an instance takes to another computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub format: u32,
    pub mods: ModList,
    #[serde(default)]
    pub loader: Option<LoaderPin>,
    #[serde(default)]
    pub launch_args: Vec<String>,
    #[serde(default, deserialize_with = "map_or_empty_array")]
    pub profiles: BTreeMap<String, BTreeMap<String, bool>>,
    /// The instance's `settings.toml`, if it has one.
    #[serde(default)]
    pub settings: Option<String>,
}

/// A map, where PHP sends an empty one as `[]`.
fn map_or_empty_array<'de, D, V>(d: D) -> Result<BTreeMap<String, V>, D::Error>
where
    D: serde::Deserializer<'de>,
    V: serde::de::DeserializeOwned,
{
    match Value::deserialize(d)? {
        Value::Array(a) if a.is_empty() => Ok(BTreeMap::new()),
        Value::Null => Ok(BTreeMap::new()),
        other => serde_json::from_value(other).map_err(serde::de::Error::custom),
    }
}

impl Kept {
    pub fn of(instance: &ksamods_store::instance::Instance) -> Kept {
        Kept {
            format: 1,
            mods: ModList::of(instance),
            loader: instance.file.loader.clone(),
            launch_args: instance.file.launch_args.clone(),
            profiles: instance.file.profiles.clone(),
            settings: std::fs::read_to_string(instance.dir.join(SETTINGS_FILE)).ok(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct KeptName {
    pub name: String,
    #[serde(default)]
    pub updated_at: Option<String>,
    /// Its public id while it's shared.
    #[serde(default)]
    pub shared: Option<String>,
}

pub fn kept() -> Result<Vec<KeptName>, Error> {
    parse("instances", get("instances", true)?)
}

/// Keeps `instance` on the account under its own name. Returns the name.
pub fn push(instance: Option<&str>) -> Result<String, Error> {
    let t = crate::mods::target(instance, false, &|_| {})?;
    let data = serde_json::to_string(&Kept::of(&t.instance)).expect("serializes");
    let path = format!("instances/{}", segment(&t.instance.name));
    send("PUT", &path, Some(json!({ "data": data })), false)?;
    Ok(t.instance.name)
}

pub fn fetch(name: &str) -> Result<Kept, Error> {
    let path = format!("instances/{}", segment(name));
    let json = get(&path, true)?;
    parse(&path, json["data"].clone())
}

pub fn forget(name: &str) -> Result<(), Error> {
    delete(&format!("instances/{}", segment(name)))
}

/// A kept instance's public page.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Shared {
    pub id: String,
    pub url: String,
}

/// Shares instance `name` (kept on the account) on a public page. Sharing
/// again gives the same id.
pub fn share(name: &str) -> Result<Shared, Error> {
    let path = format!("instances/{}/share", segment(name));
    parse(&path, send("POST", &path, None, false)?)
}

/// Takes the public page down; its id stops working.
pub fn unshare(name: &str) -> Result<(), Error> {
    delete(&format!("instances/{}/share", segment(name)))
}

/// Someone's shared instance. Its launch arguments and game settings stay
/// with its owner, so those are empty here.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SharedInstance {
    pub name: String,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    pub url: String,
    pub data: Kept,
}

/// The id in a shared instance's id, page or `ksamods://instance/` link.
pub fn shared_id(text: &str) -> &str {
    let text = text.trim().trim_end_matches('/');
    let text = text.split(['?', '#']).next().unwrap_or(text);
    text.rsplit('/').next().unwrap_or(text)
}

/// A shared instance, without signing in.
pub fn shared_instance(id: &str) -> Result<SharedInstance, Error> {
    let path = format!("shared-instances/{}", segment(shared_id(id)));
    parse(&path, get(&path, false)?)
}

/// Makes instance `name` from what was kept, all but its mods: loader,
/// launch arguments, profiles and `settings.toml`. The caller then installs
/// `kept.mods` into it, as an import does.
pub fn create_from(kept: &Kept, name: &str) -> Result<instance::Instance, Error> {
    let (mut created, _) = crate::instances::create(name)?;
    created.file.loader = kept.loader.clone();
    created.file.launch_args = kept.launch_args.clone();
    created.file.profiles = kept.profiles.clone();
    created.file.save(&created.dir.join(instance::FILE_NAME))?;
    if let Some(settings) = &kept.settings {
        let path = created.dir.join(SETTINGS_FILE);
        ksamods_store::fsutil::write_atomic(&path, settings.as_bytes())?;
    }
    Ok(created)
}

// --- Packs (M21) ---

/// The site's pack form. `of` is the pack for its next version; `id` is
/// only for a new one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PackForm {
    pub of: Option<String>,
    pub id: String,
    pub version: String,
    pub name: String,
    pub authors: String,
    pub summary: String,
    pub description: String,
    pub changelog: String,
    pub license: String,
    pub tags: Vec<String>,
    pub forums: String,
    pub repository: String,
    pub game_min: Option<String>,
    /// (id, version)
    pub mods: Vec<(String, String)>,
}

/// Publishes the pack: the site checks it and opens a pull request on the
/// index under the player's GitHub account. Returns the pull request.
pub fn publish_pack(form: &PackForm, icon: Option<&Path>) -> Result<String, Error> {
    let mut parts = Vec::new();
    let mut field = |name: &str, value: &str| {
        if !value.is_empty() {
            parts.push(Part::text(name, value));
        }
    };
    match &form.of {
        Some(of) => field("of", of),
        None => field("id", &form.id),
    }
    field("version", &form.version);
    field("name", &form.name);
    field("authors", &form.authors);
    field("abstract", &form.summary);
    field("description", &form.description);
    field("changelog", &form.changelog);
    field("license", &form.license);
    field("forums", &form.forums);
    field("repository", &form.repository);
    field("game_min", form.game_min.as_deref().unwrap_or_default());
    for (i, tag) in form.tags.iter().enumerate() {
        field(&format!("tags[{i}]"), tag);
    }
    for (i, (id, version)) in form.mods.iter().enumerate() {
        field(&format!("mods[{i}][id]"), id);
        field(&format!("mods[{i}][version]"), version);
    }
    if let Some(icon) = icon {
        let data = std::fs::read(icon).map_err(ksamods_store::Error::io(icon))?;
        let name = icon.file_name().unwrap_or_default().to_string_lossy();
        parts.push(Part::file("icon", &name, "application/octet-stream", data));
    }
    let (boundary, body) = multipart(&parts);
    let url = format!("{API}packs");
    let sent = agent()
        .post(&url)
        .header("Authorization", format!("Bearer {}", bearer()?))
        .header("Accept", "application/json")
        .content_type(format!("multipart/form-data; boundary={boundary}"))
        .send(&body[..]);
    let json = done(&url, sent)?;
    json["pull_request"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| invalid(&url, "no pull_request"))
}

// --- Crash hints (M22) ---

/// Tells ksamods.gg a launch failed and the app blamed `id` at `version`,
/// with the game's version and the other enabled mods. No sign-in.
pub fn crash_hint(
    id: &str,
    version: &str,
    game_version: Option<&str>,
    alongside: &[(String, String)],
) -> Result<(), Error> {
    let alongside: Vec<String> = alongside.iter().map(|(i, v)| format!("{i}@{v}")).collect();
    send(
        "POST",
        "crash-hints",
        Some(json!({
            "mod": id,
            "version": version,
            "game_version": game_version,
            "alongside": alongside,
        })),
        true,
    )
    .map(drop)
}

#[cfg(test)]
mod tests {
    #[test]
    fn shared_ids_from_pages_and_links() {
        for text in [
            "abc",
            "https://ksamods.gg/instances/abc/",
            "ksamods://instance/abc?x=1",
        ] {
            assert_eq!(super::shared_id(text), "abc");
        }
    }

    use super::*;

    #[test]
    fn segments_are_escaped_and_notifications_read() {
        assert_eq!(segment("My Career/2"), "My%20Career%2F2");
        let n = Notification {
            id: "1".into(),
            data: json!({"kind": "release", "subject": {"name": "Rockets"}, "version": "1.1.0"}),
            read: false,
            created_at: None,
            url: String::new(),
        };
        assert!(n.text().contains("Rockets") && n.text().contains("1.1.0"));
        let kept = Kept {
            format: 1,
            mods: ModList {
                format: 1,
                mods: vec![],
            },
            loader: None,
            launch_args: vec![],
            profiles: BTreeMap::new(),
            settings: Some(String::new()),
        };
        let text = serde_json::to_string(&kept).unwrap();
        assert_eq!(serde_json::from_str::<Kept>(&text).unwrap(), kept);
        // A shared one comes without launch arguments and settings.
        let shared: Kept =
            serde_json::from_str(r#"{"format":1,"mods":{"format":1,"mods":[]}}"#).unwrap();
        assert!(shared.launch_args.is_empty() && shared.settings.is_none());
        // PHP sends empty profiles as [].
        let php = r#"{"format":1,"mods":{"format":1,"mods":[]},"loader":null,"profiles":[]}"#;
        assert!(
            serde_json::from_str::<Kept>(php)
                .unwrap()
                .profiles
                .is_empty()
        );
    }
}
