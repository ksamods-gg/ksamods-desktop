//! Release archives: fetched to a file, checked against the index's sha256.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::Error;

/// Archives can be big, so the whole-request timeout of [`crate::agent`]
/// doesn't fit; the body gets its own, generous limit.
pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(30 * 60)))
        .user_agent(concat!("ksamods-desktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

/// Tries each URL in turn and keeps the first archive whose sha256 matches
/// (RFC 0031: any source with matching bytes is fine). `dest` only appears
/// once the bytes are checked.
pub fn fetch(agent: &ureq::Agent, urls: &[&str], sha256: &str, dest: &Path) -> Result<(), Error> {
    fetch_with(agent, urls, sha256, dest, &|_| {})
}

/// [`fetch`], calling `progress` with the bytes received so far.
pub fn fetch_with(
    agent: &ureq::Agent,
    urls: &[&str],
    sha256: &str,
    dest: &Path,
    progress: &dyn Fn(u64),
) -> Result<(), Error> {
    let part = dest.with_extension("part");
    let io = |path: &Path| {
        let path = path.to_path_buf();
        move |source| Error::Io { path, source }
    };
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(io(parent))?;
    }
    let mut last = None;
    for url in urls {
        match fetch_one(agent, url, &part, progress) {
            Ok(actual) if actual.eq_ignore_ascii_case(sha256) => {
                return std::fs::rename(&part, dest).map_err(io(dest));
            }
            Ok(actual) => {
                last = Some(Error::Checksum {
                    url: url.to_string(),
                    expected: sha256.to_lowercase(),
                    actual,
                })
            }
            Err(error) => last = Some(error),
        }
        tracing::warn!(url, error = %last.as_ref().expect("set"), "download failed");
    }
    let _ = std::fs::remove_file(&part);
    Err(last.unwrap_or(Error::Invalid("no download address".into())))
}

/// Streams the body to `path` and returns its sha256 in lower-case hex.
fn fetch_one(
    agent: &ureq::Agent,
    url: &str,
    path: &Path,
    progress: &dyn Fn(u64),
) -> Result<String, Error> {
    let network = |e: ureq::Error| match e {
        ureq::Error::StatusCode(status) => Error::Status {
            url: url.to_string(),
            status,
        },
        e => Error::Network {
            url: url.to_string(),
            message: e.to_string(),
        },
    };
    let mut response = agent.get(url).call().map_err(network)?;
    let mut body = response.body_mut().as_reader();
    let mut file = File::create(path).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut received = 0u64;
    loop {
        let n = body.read(&mut buf).map_err(|e| Error::Network {
            url: url.to_string(),
            message: e.to_string(),
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        received += n as u64;
        progress(received);
        file.write_all(&buf[..n]).map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })?;
    }
    file.sync_all().map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// A file's sha256 in lower-case hex.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut hasher = Sha256::new();
    let mut file = File::open(path)?;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    /// Serves `body` to every request; returns the base URL.
    fn serve(body: &'static [u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let mut s = stream;
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(body);
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn keeps_the_first_archive_whose_hash_matches() {
        let good = serve(b"hello");
        let bad = serve(b"tampered");
        let dir = std::env::temp_dir().join(format!("ksamods-dl-{}", std::process::id()));
        let dest = dir.join("a.zip");
        // sha256("hello")
        let sha = "2CF24DBA5FB0A30E26E83B2AC5B9E29E1B161E5C1FA7425E73043362938B9824";
        let urls = [bad.as_str(), good.as_str()];
        fetch(&agent(), &urls, sha, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"hello");

        let err = fetch(&agent(), &[bad.as_str()], sha, &dir.join("b.zip")).unwrap_err();
        assert!(matches!(err, Error::Checksum { .. }));
        assert!(!dir.join("b.zip").exists() && !dir.join("b.part").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
