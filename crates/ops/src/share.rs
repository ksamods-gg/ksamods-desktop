//! Sharing vehicles and saves through ksamods.gg (RFC 0085, 0094,
//! spec/share-host.md): signing in with the device flow, finding the mods a
//! file needs, and uploading and publishing it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ksamods_core::names::{self, NameProblem};
use ksamods_store::user_data::{self, Entry, Kind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Error;
use crate::mods::target;
use crate::shared::type_name;

// ponytail: ksamods.gg is the only registered share host; read `hosts` from
// the snapshot when a second one appears.
/// The host's upload API (`api` in its `hosts.toml` entry).
pub const API: &str = "https://ksamods.gg/api/share/v1/";
/// Where the host serves archives (`downloads` in its entry).
pub const DOWNLOADS: [&str; 2] = [
    "https://ksamods.gg/share/files/",
    "https://ksamods-share.fsn1.your-objectstorage.com/archives/",
];
/// Shown by the host when the player confirms the sign-in.
pub const CLIENT_ID: &str = "ksamods-desktop";

pub(crate) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(10 * 60)))
        .http_status_as_error(false)
        .user_agent(concat!("ksamods-desktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// The JSON answer, or the host's `{error, message}` as [`Error::Host`].
pub(crate) fn answer(
    url: &str,
    result: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Value, Error> {
    let network = |e: ureq::Error| {
        Error::Index(ksamods_index::Error::Network {
            url: url.to_string(),
            message: e.to_string(),
        })
    };
    let mut response = result.map_err(network)?;
    let status = response.status().as_u16();
    let body = response.body_mut().read_to_string().map_err(network)?;
    let json: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
    if (200..300).contains(&status) {
        return Ok(json);
    }
    let field = |k: &str| json.get(k).and_then(Value::as_str).map(str::to_string);
    Err(Error::Host {
        code: field("error").unwrap_or_else(|| format!("http_{status}")),
        message: field("message")
            .or_else(|| field("error_description"))
            .unwrap_or_else(|| format!("{url} answered HTTP {status}")),
    })
}

pub(crate) fn invalid(url: &str, what: &str) -> Error {
    Error::Index(ksamods_index::Error::Invalid(format!("{url}: {what}")))
}

// --- Sign-in (RFC 8628 device flow, spec/share-host.md rule 15) ---

#[derive(Serialize, Deserialize)]
struct Token {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    /// Unix seconds.
    #[serde(default)]
    expires_at: Option<u64>,
}

fn token_path() -> Result<PathBuf, Error> {
    Ok(ksamods_store::paths::app_dir()
        .map_err(Error::NoAppDir)?
        .join("share-token.json"))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn save_token(json: &Value) -> Result<Token, Error> {
    let url = format!("{API}oauth/token");
    let token = Token {
        access_token: json
            .get("access_token")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(&url, "no access_token"))?
            .to_string(),
        refresh_token: json
            .get("refresh_token")
            .and_then(Value::as_str)
            .map(str::to_string),
        expires_at: json
            .get("expires_in")
            .and_then(Value::as_u64)
            .map(|s| now() + s),
    };
    let path = token_path()?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(ksamods_store::Error::io(dir))?;
    }
    ksamods_store::fsutil::write_atomic(
        &path,
        serde_json::to_string(&token)
            .expect("serializes")
            .as_bytes(),
    )?;
    Ok(token)
}

/// Whether a sign-in is stored (it may still have expired).
pub fn signed_in() -> bool {
    token_path().is_ok_and(|p| p.is_file())
}

pub fn sign_out() -> Result<(), Error> {
    let path = token_path()?;
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(ksamods_store::Error::io(&path)(e).into())
        }
        _ => Ok(()),
    }
}

/// What the player opens and types to confirm the sign-in.
#[derive(Debug, Clone, Deserialize)]
pub struct DeviceCode {
    pub user_code: String,
    pub verification_uri: String,
    #[serde(default)]
    pub verification_uri_complete: Option<String>,
    device_code: String,
    #[serde(default = "five")]
    interval: u64,
    expires_in: u64,
}

fn five() -> u64 {
    5
}

impl DeviceCode {
    /// The page to open: with the code filled in when the host offers that.
    pub fn page(&self) -> &str {
        self.verification_uri_complete
            .as_deref()
            .unwrap_or(&self.verification_uri)
    }
}

pub fn sign_in_start() -> Result<DeviceCode, Error> {
    let url = format!("{API}oauth/device_authorization");
    let json = answer(
        &url,
        agent().post(&url).send_form([("client_id", CLIENT_ID)]),
    )?;
    serde_json::from_value(json).map_err(|e| invalid(&url, &e.to_string()))
}

/// Waits until the player confirms `code` on the host's page, then stores
/// the token. `cancelled` is checked between polls.
pub fn sign_in_wait(code: &DeviceCode, cancelled: &dyn Fn() -> bool) -> Result<(), Error> {
    let url = format!("{API}oauth/token");
    let deadline = now() + code.expires_in;
    let mut interval = code.interval.max(1);
    let agent = agent();
    loop {
        std::thread::sleep(Duration::from_secs(interval));
        if cancelled() || now() > deadline {
            return Err(Error::Host {
                code: "expired_token".into(),
                message: t_expired(),
            });
        }
        let sent = agent.post(&url).send_form([
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("device_code", code.device_code.as_str()),
            ("client_id", CLIENT_ID),
        ]);
        match answer(&url, sent) {
            Ok(json) => return save_token(&json).map(drop),
            Err(Error::Host { code, .. }) if code == "authorization_pending" => {}
            Err(Error::Host { code, .. }) if code == "slow_down" => interval += 5,
            Err(e) => return Err(e),
        }
    }
}

fn t_expired() -> String {
    rust_i18n::t!("share.sign_in_expired").to_string()
}

/// The bearer token, refreshed when it has expired and the host gave a
/// refresh token. An expired sign-in without one is dropped.
pub(crate) fn bearer() -> Result<String, Error> {
    let path = token_path()?;
    let text = std::fs::read_to_string(&path).map_err(|_| Error::NotSignedIn)?;
    let token: Token = serde_json::from_str(&text).map_err(|_| Error::NotSignedIn)?;
    if token.expires_at.is_none_or(|at| at > now() + 60) {
        return Ok(token.access_token);
    }
    let Some(refresh) = token.refresh_token else {
        let _ = sign_out();
        return Err(Error::NotSignedIn);
    };
    let url = format!("{API}oauth/token");
    let sent = agent().post(&url).send_form([
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh.as_str()),
        ("client_id", CLIENT_ID),
    ]);
    match answer(&url, sent) {
        Ok(json) => Ok(save_token(&json)?.access_token),
        Err(Error::Host { .. }) => {
            let _ = sign_out();
            Err(Error::NotSignedIn)
        }
        Err(e) => Err(e),
    }
}

// --- What a vehicle or save needs (RFC 0085 "The dependencies") ---

/// A mod the file needs: `min` is the version ksamods installed, none for a
/// mod put there by hand.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Need {
    pub id: String,
    pub min: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Prepared {
    pub instance: String,
    pub entry: Entry,
    pub needs: Vec<Need>,
    /// Content ids that more than one mod defines, with those mods; every
    /// one of them is in `needs`, and the publisher picks.
    pub ambiguous: Vec<(String, Vec<String>)>,
    /// A save's files other than `meta.toml` and `universe.xml`: a mod's
    /// state, which the game itself never writes.
    pub extra_files: Vec<String>,
    /// Set when the name fails the game's rule; the host will refuse it.
    #[serde(skip)]
    pub name_problem: Option<NameProblem>,
}

/// The attributes that name content in a vehicle or save file
/// (research/vehicles-and-saves.md, "The content a file names").
const NAMING: [&str; 5] = [
    "InstanceOf",
    "SubstancePhaseId",
    "Character",
    "Celestial",
    "Ecotype",
];

/// Every value of `attr="…"` in `text`.
fn attr_values<'a>(text: &'a str, attr: &str) -> Vec<&'a str> {
    let pattern = format!(" {attr}=\"");
    text.match_indices(&pattern)
        .filter_map(|(at, _)| {
            let rest = &text[at + pattern.len()..];
            rest.find('"').map(|end| &rest[..end])
        })
        .collect()
}

/// The content ids a vehicle or save file names.
fn named_ids(xml: &str) -> BTreeSet<String> {
    let mut ids: BTreeSet<String> = NAMING
        .iter()
        .flat_map(|a| attr_values(xml, a))
        .map(str::to_string)
        .collect();
    // A save's vehicles name their parent body as `<ParentBody Id="…"`.
    for (at, _) in xml.match_indices("<ParentBody ") {
        let tag = &xml[at..xml[at..].find('>').map_or(xml.len(), |e| at + e)];
        ids.extend(attr_values(tag, "Id").into_iter().map(str::to_string));
    }
    ids
}

/// The ids a mod defines: every `Id="…"` in its XML files.
// ponytail: collects nested ids too; harmless, since only ids the file names
// are looked up. Parse the `assets` of `mod.toml` if that ever matches wrongly.
fn defined_ids(dir: &Path, out: &mut BTreeSet<String>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_dir() {
            defined_ids(&path, out);
        } else if path
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("xml"))
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            out.extend(attr_values(&text, "Id").into_iter().map(str::to_string));
        }
    }
}

/// Finds what sharing `name` needs (RFC 0085 sharing steps 1 to 6): the
/// instance's enabled mods that define the ids its file names, one entry
/// per mod, a save's extra files and whether the name passes the rule.
pub fn prepare(instance: Option<&str>, kind: Kind, name: &str) -> Result<Prepared, Error> {
    let t = target(instance, false, &|_| {})?;
    let entry = user_data::find(&t.instance.dir, kind, name)?;
    let file = entry.dir.join(kind.file());
    let xml = std::fs::read_to_string(&file).map_err(ksamods_store::Error::io(&file))?;
    let wanted = named_ids(&xml);

    let mut by_id: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mods_dir = t.instance.dir.join("mods");
    for e in std::fs::read_dir(&mods_dir).into_iter().flatten().flatten() {
        let folder = e.file_name().to_string_lossy().into_owned();
        let managed = t
            .instance
            .file
            .mods
            .iter()
            .find(|(k, _)| names::same(k, &folder));
        if managed.is_some_and(|(_, m)| !m.enabled) || !e.path().is_dir() {
            continue;
        }
        let mut ids = BTreeSet::new();
        defined_ids(&e.path(), &mut ids);
        for id in ids.intersection(&wanted) {
            by_id.entry(id.clone()).or_default().push(folder.clone());
        }
    }
    let ambiguous = by_id
        .iter()
        .filter(|(_, mods)| mods.len() > 1)
        .map(|(id, mods)| (id.clone(), mods.clone()))
        .collect();
    let mut needs: Vec<Need> = by_id
        .into_values()
        .flatten()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|folder| Need {
            min: t
                .instance
                .file
                .mods
                .iter()
                .find(|(k, _)| names::same(k, &folder))
                .map(|(_, m)| m.version.clone()),
            id: folder,
        })
        .collect();
    needs.sort_by_key(|n| n.id.to_lowercase());

    let mut extra_files = Vec::new();
    if kind == Kind::Save {
        let mut files = BTreeMap::new();
        list_files(&entry.dir, &entry.dir, &mut files);
        extra_files = files
            .into_keys()
            .filter(|f| f != "meta.toml" && f != "universe.xml")
            .collect();
    }
    Ok(Prepared {
        instance: t.instance.name,
        name_problem: names::check_user_data(&entry.name).err(),
        entry,
        needs,
        ambiguous,
        extra_files,
    })
}

fn list_files(base: &Path, dir: &Path, out: &mut BTreeMap<String, ()>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_dir() {
            list_files(base, &path, out);
        } else if let Ok(rel) = path.strip_prefix(base) {
            out.insert(rel.to_string_lossy().replace('\\', "/"), ());
        }
    }
}

/// The dependency list as the host takes it: RFC 0085's TOML.
pub fn dependencies_toml(needs: &[Need]) -> String {
    let mut out = String::new();
    for n in needs {
        out += &format!("[[dependencies]]\nid = {:?}\nkind = \"required\"\n", n.id);
        if let Some(min) = &n.min {
            out += &format!("min = {min:?}\n");
        }
        out += "\n";
    }
    out
}

// --- Upload and publish (spec/share-host.md rule 15) ---

#[derive(Debug, Clone, Deserialize)]
pub struct Check {
    pub name: String,
    pub passed: bool,
    #[serde(default)]
    pub message: Option<String>,
}

/// The host's answer to an upload: checks passed, nothing published yet.
#[derive(Debug, Clone, Deserialize)]
pub struct Upload {
    pub upload: String,
    #[serde(default)]
    pub checks: Vec<Check>,
    /// The version the host proposes.
    #[serde(default)]
    pub version: Option<String>,
    /// The listing text to show.
    #[serde(default)]
    pub listing: Option<Value>,
    #[serde(default)]
    pub expires: Option<String>,
}

/// One field of a `multipart/form-data` body.
pub(crate) struct Part {
    name: String,
    file: Option<String>,
    kind: &'static str,
    data: Vec<u8>,
}

impl Part {
    pub(crate) fn text(name: &str, value: &str) -> Part {
        Part {
            name: name.into(),
            file: None,
            kind: "text/plain; charset=utf-8",
            data: value.as_bytes().to_vec(),
        }
    }

    pub(crate) fn file(name: &str, file: &str, kind: &'static str, data: Vec<u8>) -> Part {
        Part {
            name: name.into(),
            file: Some(file.replace('"', "")),
            kind,
            data,
        }
    }
}

/// The boundary and body of a `multipart/form-data` request.
pub(crate) fn multipart(parts: &[Part]) -> (String, Vec<u8>) {
    let boundary = format!("ksamods-{:x}", now() ^ u64::from(std::process::id()));
    let mut body = Vec::new();
    for part in parts {
        let filename = part
            .file
            .as_ref()
            .map(|f| format!("; filename=\"{f}\""))
            .unwrap_or_default();
        body.extend_from_slice(
            format!(
                "--{boundary}
Content-Disposition: form-data; name=\"{}\"{filename}
Content-Type: {}

",
                part.name, part.kind
            )
            .as_bytes(),
        );
        body.extend_from_slice(&part.data);
        body.extend_from_slice(
            b"
",
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}--
"
        )
        .as_bytes(),
    );
    (boundary, body)
}

/// Zips the prepared vehicle or save and uploads it with `needs`; for a
/// new version of an existing listing, `listing` is its id.
pub fn upload(prepared: &Prepared, needs: &[Need], listing: Option<&str>) -> Result<Upload, Error> {
    let token = bearer()?;
    let dir = ksamods_store::paths::app_dir()
        .map_err(Error::NoAppDir)?
        .join("share");
    std::fs::create_dir_all(&dir).map_err(ksamods_store::Error::io(&dir))?;
    let archive = dir.join(format!("{}.zip", prepared.entry.name));
    user_data::zip(&prepared.entry, &archive)?;
    let bytes = std::fs::read(&archive).map_err(ksamods_store::Error::io(&archive));
    let _ = std::fs::remove_file(&archive);
    let bytes = bytes?;

    let zip_name = format!("{}.zip", prepared.entry.name.replace('"', ""));
    let mut parts = vec![
        Part::file("archive", &zip_name, "application/zip", bytes),
        Part::text("dependencies", &dependencies_toml(needs)),
    ];
    if let Some(id) = listing {
        parts.push(Part::text("listing", id));
    }
    let (boundary, body) = multipart(&parts);

    let url = format!("{API}uploads");
    let sent = agent()
        .post(&url)
        .header("Authorization", format!("Bearer {token}"))
        .content_type(format!("multipart/form-data; boundary={boundary}"))
        .send(&body[..]);
    let json = match answer(&url, sent) {
        Err(Error::Host { code, .. }) if code == "unauthorized" => {
            let _ = sign_out();
            return Err(Error::NotSignedIn);
        }
        other => other?,
    };
    serde_json::from_value(json).map_err(|e| invalid(&url, &e.to_string()))
}

/// The listing fields for a new id (RFC 0031's shared authored core).
#[derive(Debug, Clone, Default, Serialize)]
pub struct NewListing {
    pub id: String,
    pub name: String,
    pub authors: Vec<String>,
    #[serde(rename = "abstract")]
    pub summary: String,
    pub license: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

/// What the host published.
#[derive(Debug, Clone, Deserialize)]
pub struct Published {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub version: String,
    #[serde(default)]
    pub pull_request: Option<String>,
}

/// Publishes an upload as `version`, with the listing fields for a new id.
pub fn publish(upload: &str, version: &str, new: Option<&NewListing>) -> Result<Published, Error> {
    let token = bearer()?;
    let mut body = serde_json::json!({ "version": version, "status": "stable" });
    if let Some(new) = new {
        let fields = serde_json::to_value(new).expect("serializes");
        body.as_object_mut()
            .expect("an object")
            .extend(fields.as_object().expect("an object").clone());
    }
    let url = format!("{API}uploads/{upload}/publish");
    let sent = agent()
        .post(&url)
        .header("Authorization", format!("Bearer {token}"))
        .content_type("application/json")
        .send(body.to_string().as_bytes());
    let json = answer(&url, sent)?;
    serde_json::from_value(json).map_err(|e| invalid(&url, &e.to_string()))
}

/// The page of a published listing on the host.
pub fn page(kind: Kind, id: &str) -> String {
    format!("https://ksamods.gg/{}s/{id}", type_name(kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_names_its_parts_and_bodies() {
        let xml = r#"<VehicleSaveData Id="x"><RootPartRef InstanceOf="A_Part" LocalInstanceId="1">
            <TankData InstanceOf="Tank"><Mole SubstancePhaseId="LOX" /></TankData></RootPartRef>
            <ParentBody Id="Mun" /><Kitten Character="Bob" /></VehicleSaveData>"#;
        let ids: Vec<String> = named_ids(xml).into_iter().collect();
        assert_eq!(ids, ["A_Part", "Bob", "LOX", "Mun", "Tank"]);
    }

    #[test]
    fn dependencies_are_written_as_toml() {
        let toml = dependencies_toml(&[
            Need {
                id: "Parts".into(),
                min: Some("1.4.0".into()),
            },
            Need {
                id: "ByHand".into(),
                min: None,
            },
        ]);
        assert_eq!(
            toml,
            "[[dependencies]]\nid = \"Parts\"\nkind = \"required\"\nmin = \"1.4.0\"\n\n[[dependencies]]\nid = \"ByHand\"\nkind = \"required\"\n\n"
        );
    }
}
