use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use ksamods_core::model::Index;

use crate::{Error, parse};

const BODY_LIMIT: u64 = 256 * 1024 * 1024;

/// A cached snapshot in one folder: `<name>.json` and `<name>.meta.json`,
/// `index` for the main one.
pub struct Cache {
    dir: PathBuf,
    name: &'static str,
}

/// What the cache knows about the copy it holds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    pub url: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// When the copy was last confirmed current (a 200 or a 304), Unix seconds.
    pub checked_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    Updated,
    NotModified,
}

impl Cache {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self::named(dir, "index")
    }

    /// The cache of another snapshot file in the same folder, such as
    /// `snapshot-vehicles` (RFC 0094).
    pub fn named(dir: impl Into<PathBuf>, name: &'static str) -> Self {
        Self {
            dir: dir.into(),
            name,
        }
    }

    fn body_path(&self) -> PathBuf {
        self.dir.join(format!("{}.json", self.name))
    }

    fn meta_path(&self) -> PathBuf {
        self.dir.join(format!("{}.meta.json", self.name))
    }

    pub fn meta(&self) -> Option<Meta> {
        let bytes = fs::read(self.meta_path()).ok()?;
        let meta: Meta = serde_json::from_slice(&bytes).ok()?;
        self.body_path().exists().then_some(meta)
    }

    /// How long ago the copy was last confirmed current; `None` without a copy.
    pub fn age(&self) -> Option<Duration> {
        let checked = UNIX_EPOCH + Duration::from_secs(self.meta()?.checked_at);
        Some(
            SystemTime::now()
                .duration_since(checked)
                .unwrap_or_default(),
        )
    }

    pub fn read(&self) -> Result<Index, Error> {
        if self.meta().is_none() {
            return Err(Error::NoCache);
        }
        let path = self.body_path();
        let bytes = fs::read(&path).map_err(|source| Error::Io { path, source })?;
        parse(&bytes)
    }

    /// A conditional GET: an unchanged index costs one 304. The new copy is
    /// parsed before it replaces the old one, so a bad download never
    /// overwrites a good cache.
    pub fn refresh(&self, agent: &ureq::Agent, url: &str) -> Result<Refresh, Error> {
        let previous = self.meta().filter(|m| m.url == url);
        let mut request = agent.get(url);
        if let Some(meta) = &previous {
            if let Some(etag) = &meta.etag {
                request = request.header("If-None-Match", etag);
            }
            if let Some(modified) = &meta.last_modified {
                request = request.header("If-Modified-Since", modified);
            }
        }

        let network = |e: ureq::Error| match e {
            ureq::Error::StatusCode(status) => Error::Status {
                url: url.into(),
                status,
            },
            other => Error::Network {
                url: url.into(),
                message: other.to_string(),
            },
        };
        let mut response = request.call().map_err(network)?;
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };

        if response.status() == 304
            && let Some(meta) = previous
        {
            self.write_meta(&Meta {
                checked_at: now(),
                ..meta
            })?;
            return Ok(Refresh::NotModified);
        }
        if !response.status().is_success() {
            return Err(Error::Status {
                url: url.into(),
                status: response.status().as_u16(),
            });
        }

        let etag = header("etag");
        let last_modified = header("last-modified");
        let body = response
            .body_mut()
            .with_config()
            .limit(BODY_LIMIT)
            .read_to_vec()
            .map_err(network)?;
        parse(&body)?;

        fs::create_dir_all(&self.dir).map_err(|source| Error::Io {
            path: self.dir.clone(),
            source,
        })?;
        write_atomic(&self.body_path(), &body)?;
        self.write_meta(&Meta {
            url: url.into(),
            etag,
            last_modified,
            checked_at: now(),
        })?;
        Ok(Refresh::Updated)
    }

    fn write_meta(&self, meta: &Meta) -> Result<(), Error> {
        let bytes = serde_json::to_vec_pretty(meta).expect("meta serializes");
        write_atomic(&self.meta_path(), &bytes)
    }
}

/// Write to a temp file beside the target, then rename over it.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)
        .and_then(|()| fs::rename(&tmp, path))
        .map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Policy, agent, load};
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    const BODY: &str =
        r#"{"snapshot_version":1,"listings":[{"id":"A","index_status":{"state":"delisted"}}]}"#;

    /// Serves canned responses to sequential requests and reports each request's headers.
    fn serve(responses: Vec<String>) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/index.json", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for response in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    head.push_str(&line);
                }
                tx.send(head).unwrap();
                stream.write_all(response.as_bytes()).unwrap();
            }
        });
        (url, rx)
    }

    fn ok(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    const NOT_MODIFIED: &str =
        "HTTP/1.1 304 Not Modified\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n";

    fn temp_cache(name: &str) -> Cache {
        let dir = std::env::temp_dir().join(format!("ksamods-index-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Cache::new(dir)
    }

    #[test]
    fn second_fetch_is_conditional_and_304_keeps_the_copy() {
        let (url, requests) = serve(vec![ok(BODY), NOT_MODIFIED.into()]);
        let cache = temp_cache("conditional");
        let agent = agent();

        assert_eq!(cache.refresh(&agent, &url).unwrap(), Refresh::Updated);
        assert!(
            !requests
                .recv()
                .unwrap()
                .to_lowercase()
                .contains("if-none-match")
        );

        assert_eq!(cache.refresh(&agent, &url).unwrap(), Refresh::NotModified);
        assert!(requests.recv().unwrap().contains("\"v1\""));

        assert!(cache.read().unwrap().listing("A").unwrap().is_delisted());
        let _ = fs::remove_dir_all(&cache.dir);
    }

    #[test]
    fn bad_download_never_replaces_a_good_cache() {
        let (url, _requests) = serve(vec![ok(BODY), ok("<html>oops</html>")]);
        let cache = temp_cache("bad-download");
        let agent = agent();
        cache.refresh(&agent, &url).unwrap();

        // The second copy has no matching etag to send, so force a full fetch.
        fs::remove_file(cache.meta_path()).unwrap();
        cache
            .write_meta(&Meta {
                url: url.clone(),
                etag: None,
                last_modified: None,
                checked_at: 0,
            })
            .unwrap();
        assert!(matches!(
            cache.refresh(&agent, &url),
            Err(Error::Invalid(_))
        ));
        assert!(cache.read().is_ok());
        let _ = fs::remove_dir_all(&cache.dir);
    }

    #[test]
    fn offline_without_cache_says_so_and_fallback_uses_cache() {
        let cache = temp_cache("offline");
        let agent = agent();
        assert!(matches!(
            load(&cache, &agent, "http://127.0.0.1:9/", Policy::Offline),
            Err(Error::NoCache)
        ));

        let (url, _requests) = serve(vec![ok(BODY)]);
        load(&cache, &agent, &url, Policy::Always).unwrap();
        // Port 9 (discard) refuses the connection, so the cache stands in.
        let loaded = load(&cache, &agent, "http://127.0.0.1:9/", Policy::Always).unwrap();
        assert!(loaded.stale_because.is_some());
        assert!(loaded.index.listing("A").is_some());
        let _ = fs::remove_dir_all(&cache.dir);
    }
}
