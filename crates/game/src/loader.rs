//! Installed loaders: write the game path into their config and start them
//! for an instance, all from what the listing provides (RFC 0035, 0049,
//! 0067). Nothing here knows a loader by name.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use ksamods_core::model::{Configure, Provides};

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("couldn't read or write {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The loader's config file exists but can't be read; it's left alone.
    #[error("{path} isn't valid: {message}")]
    Config { path: PathBuf, message: String },
    /// A config format, runtime or launch shape this version doesn't know.
    #[error("the loader asks for {0}, which this version of ksamods doesn't know")]
    Unknown(String),
    #[error("{0} isn't in the installed loader")]
    Missing(PathBuf),
    #[error("couldn't start {program}: {source}")]
    Start {
        program: String,
        source: std::io::Error,
    },
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> LaunchError {
    let path = path.to_path_buf();
    move |source| LaunchError::Io { path, source }
}

/// Writes the game folder into the key `[provides.configure]` names, keeping
/// everything else in the file. A missing file is created with that key only.
pub fn configure(loader_dir: &Path, cfg: &Configure, game_dir: &Path) -> Result<(), LaunchError> {
    let Some(key) = &cfg.game_path else {
        return Ok(());
    };
    let path = loader_dir.join(&cfg.file);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(io(&path)(e)),
    };
    let invalid = |message: String| LaunchError::Config {
        path: path.clone(),
        message,
    };
    let value = game_dir.to_string_lossy().into_owned();
    let keys: Vec<&str> = key.split('.').collect();
    let out = match cfg.format.as_str() {
        "json" => {
            let mut doc: serde_json::Value = match &text {
                Some(t) if !t.trim().is_empty() => {
                    serde_json::from_str(t.trim_start_matches('\u{feff}'))
                        .map_err(|e| invalid(e.to_string()))?
                }
                _ => serde_json::json!({}),
            };
            let mut node = &mut doc;
            for k in &keys[..keys.len() - 1] {
                let obj = node
                    .as_object_mut()
                    .ok_or_else(|| invalid(format!("{key} isn't inside an object")))?;
                node = obj.entry(*k).or_insert_with(|| serde_json::json!({}));
            }
            let obj = node
                .as_object_mut()
                .ok_or_else(|| invalid(format!("{key} isn't inside an object")))?;
            obj.insert(
                keys[keys.len() - 1].to_string(),
                serde_json::Value::String(value),
            );
            serde_json::to_string_pretty(&doc).expect("json serializes")
        }
        "toml" => {
            let mut doc: toml::Table = match &text {
                Some(t) => t
                    .parse()
                    .map_err(|e: toml::de::Error| invalid(e.to_string()))?,
                None => toml::Table::new(),
            };
            let mut node = &mut doc;
            for k in &keys[..keys.len() - 1] {
                node = node
                    .entry(*k)
                    .or_insert_with(|| toml::Value::Table(toml::Table::new()))
                    .as_table_mut()
                    .ok_or_else(|| invalid(format!("{key} isn't inside a table")))?;
            }
            node.insert(keys[keys.len() - 1].to_string(), toml::Value::String(value));
            toml::to_string_pretty(&doc).expect("toml serializes")
        }
        other => return Err(LaunchError::Unknown(format!("config format \"{other}\""))),
    };
    if text.as_deref() == Some(out.as_str()) {
        return Ok(());
    }
    std::fs::write(&path, out).map_err(io(&path))
}

/// The game folder a loader's config points at, if it names one. Used to
/// find the game through a loader someone installed by hand.
pub fn configured_game_dir(loader_dir: &Path, cfg: &Configure) -> Option<PathBuf> {
    let key = cfg.game_path.as_ref()?;
    let text = std::fs::read_to_string(loader_dir.join(&cfg.file)).ok()?;
    let found = match cfg.format.as_str() {
        "json" => {
            let doc: serde_json::Value =
                serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
            key.split('.')
                .try_fold(&doc, |n, k| n.get(k))?
                .as_str()?
                .to_string()
        }
        "toml" => {
            let doc: toml::Table = text.parse().ok()?;
            let mut keys = key.split('.');
            let first = doc.get(keys.next()?)?;
            keys.try_fold(first, |n, k| n.get(k))?.as_str()?.to_string()
        }
        _ => return None,
    };
    let path = PathBuf::from(found);
    // StarMap accepts the folder or `KSA.dll` itself.
    Some(
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("dll"))
        {
            path.parent()?.to_path_buf()
        } else {
            path
        },
    )
}

/// The file a launch starts for this platform: the `[provides.platform]`
/// entry, else `[provides].launch`.
pub fn launch_file(provides: &Provides, os: &str) -> Option<String> {
    match provides.platform.get(os) {
        Some(p) => Some(p.launch.clone()),
        None => provides.launch.clone(),
    }
}

/// What to run, with what, from where.
#[derive(Debug, Clone, PartialEq)]
pub struct Prepared {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub env: Vec<(String, OsString)>,
    pub cwd: PathBuf,
}

pub fn prepare(
    provides: &Provides,
    loader_dir: &Path,
    instance_root: &Path,
    extra_args: &[String],
    os: &str,
) -> Result<Prepared, LaunchError> {
    let entry = provides.platform.get(os);
    let launch =
        launch_file(provides, os).ok_or_else(|| LaunchError::Unknown("no launch file".into()))?;
    let file = loader_dir.join(&launch);
    if !file.is_file() {
        return Err(LaunchError::Missing(PathBuf::from(launch)));
    }
    let (program, mut args) = match entry.and_then(|e| e.runtime.as_deref()) {
        None => (file.into_os_string(), Vec::new()),
        // Found through the PATH when it starts.
        Some("dotnet") => (OsString::from("dotnet"), vec![file.into_os_string()]),
        Some(other) => return Err(LaunchError::Unknown(format!("runtime \"{other}\""))),
    };
    let mut env = Vec::new();
    if let Some(handover) = &provides.instance {
        if let Some(flag) = &handover.flag {
            args.push(flag.into());
            args.push(instance_root.into());
        }
        if let Some(variable) = &handover.variable {
            env.push((variable.clone(), instance_root.into()));
        }
    }
    args.extend(extra_args.iter().map(OsString::from));
    Ok(Prepared {
        program,
        args,
        env,
        cwd: loader_dir.to_path_buf(),
    })
}

/// Starts the loader with its console output going to `output`.
pub fn start(prepared: &Prepared, output: &Path) -> Result<Child, LaunchError> {
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).map_err(io(parent))?;
    }
    let out = std::fs::File::create(output).map_err(io(output))?;
    let err = out.try_clone().map_err(io(output))?;
    let mut command = Command::new(&prepared.program);
    command
        .args(&prepared.args)
        .envs(prepared.env.iter().map(|(k, v)| (k, v)))
        .current_dir(&prepared.cwd)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // A console loader would open a console window; its output goes to
        // the file instead.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.spawn().map_err(|source| LaunchError::Start {
        program: prepared.program.to_string_lossy().into_owned(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ksamods_core::model::{InstanceHandover, PlatformLaunch};

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ksamods-loader-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn writes_the_game_path_and_keeps_the_rest() {
        let dir = temp("cfg");
        let game = Path::new("C:/Games/KSA");
        let json = Configure {
            file: "c.json".into(),
            format: "json".into(),
            game_path: Some("GameLocation".into()),
        };
        std::fs::write(
            dir.join("c.json"),
            "\u{feff}{\"GameLocation\": \"old\", \"GameArguments\": []}",
        )
        .unwrap();
        configure(&dir, &json, game).unwrap();
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("c.json")).unwrap()).unwrap();
        assert_eq!(doc["GameLocation"], "C:/Games/KSA");
        assert!(doc["GameArguments"].is_array());
        assert_eq!(configured_game_dir(&dir, &json).unwrap(), game);

        let toml_cfg = Configure {
            file: "o.toml".into(),
            format: "toml".into(),
            game_path: Some("game.path".into()),
        };
        configure(&dir, &toml_cfg, game).unwrap();
        assert!(
            std::fs::read_to_string(dir.join("o.toml"))
                .unwrap()
                .contains("[game]")
        );
        assert_eq!(configured_game_dir(&dir, &toml_cfg).unwrap(), game);

        std::fs::write(dir.join("c.json"), "{broken").unwrap();
        assert!(matches!(
            configure(&dir, &json, game),
            Err(LaunchError::Config { .. })
        ));
        let odd = Configure {
            format: "ini".into(),
            ..json
        };
        assert!(matches!(
            configure(&dir, &odd, game),
            Err(LaunchError::Unknown(_))
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn prepares_flag_variable_runtime_and_extra_args() {
        let dir = temp("prep");
        std::fs::write(dir.join("L.exe"), "").unwrap();
        std::fs::write(dir.join("L.dll"), "").unwrap();
        let mut provides = Provides {
            launch: Some("L.exe".into()),
            instance: Some(InstanceHandover {
                flag: Some("-InstancePath".into()),
                variable: Some("L_INSTANCE".into()),
            }),
            ..Default::default()
        };
        provides.platform.insert(
            "linux".into(),
            PlatformLaunch {
                launch: "L.dll".into(),
                runtime: Some("dotnet".into()),
            },
        );
        let root = Path::new("/lib/instances/Career");
        let p = prepare(
            &provides,
            &dir,
            root,
            &["-fixed-viewport".into()],
            "windows",
        )
        .unwrap();
        assert_eq!(p.program, dir.join("L.exe").into_os_string());
        assert_eq!(
            p.args,
            ["-InstancePath", "/lib/instances/Career", "-fixed-viewport"].map(OsString::from)
        );
        assert_eq!(p.env, [("L_INSTANCE".to_string(), OsString::from(root))]);
        assert_eq!(p.cwd, dir);

        let p = prepare(&provides, &dir, root, &[], "linux").unwrap();
        assert_eq!(p.program, "dotnet");
        assert_eq!(p.args[0], dir.join("L.dll").into_os_string());

        provides.launch = Some("Gone.exe".into());
        assert!(matches!(
            prepare(&provides, &dir, root, &[], "windows"),
            Err(LaunchError::Missing(_))
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
