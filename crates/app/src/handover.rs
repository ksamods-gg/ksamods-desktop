//! One running app (M8). The running app listens on `127.0.0.1:<random
//! port>` and writes the port and a random token to `handover` in the app
//! folder. A second start sends the token and its `ksamods://` link (or
//! nothing, to bring the window forward) and exits. When nothing answers,
//! the second start runs normally and listens itself.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, SystemTime};

use ksamods_ops::ksamods_core::deeplink::SCHEME;

const FILE: &str = "handover";
const WAIT: Duration = Duration::from_secs(2);

/// Sends `link` (empty for none) to the running app. True when it took it,
/// so this process can exit.
pub fn hand_over(app_dir: &Path, link: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(app_dir.join(FILE)) else {
        return false;
    };
    let mut lines = text.lines();
    let (Some(Ok(port)), Some(token)) = (lines.next().map(str::parse::<u16>), lines.next()) else {
        return false;
    };
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, WAIT) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(WAIT));
    if writeln!(stream, "{token}\n{link}").is_err() {
        return false;
    }
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).is_ok() && answer.trim() == "ok"
}

/// Starts listening and writes the handover file. Each link handed over
/// arrives on the receiver, an empty one meaning "come to the front".
pub fn listen(app_dir: &Path) -> std::io::Result<mpsc::Receiver<String>> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let token = token();
    std::fs::create_dir_all(app_dir)?;
    let file = app_dir.join(FILE);
    let tmp = app_dir.join(format!("{FILE}.tmp"));
    std::fs::write(&tmp, format!("{port}\n{token}\n"))?;
    std::fs::rename(&tmp, &file)?;
    let (send, receive) = mpsc::channel();
    std::thread::Builder::new()
        .name("handover".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                if let Some(link) = answer(stream, &token)
                    && send.send(link).is_err()
                {
                    break;
                }
            }
        })?;
    Ok(receive)
}

/// Reads one handover; the link when the token matches and the link is
/// empty or a `ksamods://` one. Anything else is closed without a word.
fn answer(stream: TcpStream, token: &str) -> Option<String> {
    let _ = stream.set_read_timeout(Some(WAIT));
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let (mut sent_token, mut link) = (String::new(), String::new());
    reader.read_line(&mut sent_token).ok()?;
    reader.read_line(&mut link).ok()?;
    let link = link.trim().to_string();
    let scheme = link
        .get(..SCHEME.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(SCHEME));
    if sent_token.trim() != token || !(link.is_empty() || scheme) {
        return None;
    }
    (&stream).write_all(b"ok\n").ok()?;
    Some(link)
}

/// 128 bits nobody else on the machine can read from memory or guess:
/// std's `RandomState` keys come from the OS's random source.
fn token() -> String {
    let now = SystemTime::now();
    let a = RandomState::new().hash_one(now);
    let b = RandomState::new().hash_one((now, std::process::id()));
    format!("{a:016x}{b:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_start_hands_its_link_over() {
        let dir = std::env::temp_dir().join(format!("ksamods-handover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!hand_over(&dir, ""), "nothing listens yet");

        let receive = listen(&dir).unwrap();
        assert!(hand_over(&dir, "ksamods://mod/DeltaVMap"));
        assert_eq!(
            receive.recv_timeout(WAIT).unwrap(),
            "ksamods://mod/DeltaVMap"
        );
        assert!(hand_over(&dir, ""));
        assert_eq!(receive.recv_timeout(WAIT).unwrap(), "");

        // Not a ksamods link, or the wrong token: refused.
        assert!(!hand_over(&dir, "https://example.com"));
        let file = dir.join(FILE);
        let text = std::fs::read_to_string(&file).unwrap();
        let port = text.lines().next().unwrap();
        std::fs::write(&file, format!("{port}\nwrong\n")).unwrap();
        assert!(!hand_over(&dir, ""));
        assert!(receive.try_recv().is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
