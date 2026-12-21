//! Client/daemon messaging over a Unix domain socket: one JSON request line, one JSON reply line.

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::event::{Event, EventSender};

pub const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    /// Fire an event, with optional environment for its subscribers. Values are always strings.
    Trigger {
        event: String,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    Reload,
    Exit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    pub fn ok() -> Self {
        Response { ok: true, error: None }
    }

    pub fn error(msg: impl Into<String>) -> Self {
        Response { ok: false, error: Some(msg.into()) }
    }
}

/// Binds the daemon socket, refusing if another instance is already listening on it.
pub fn bind(path: &Path) -> io::Result<UnixListener> {
    if UnixStream::connect(path).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!("another instance is already running on {}", path.display()),
        ));
    }
    // A leftover socket file from a crashed instance.
    let _ = std::fs::remove_file(path);
    UnixListener::bind(path)
}

/// Accepts connections on a background thread, forwarding each request to the event loop.
pub fn serve(listener: UnixListener, sender: EventSender) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let sender = sender.clone();
            thread::spawn(move || handle_connection(stream, &sender));
        }
    })
}

fn handle_connection(stream: UnixStream, sender: &EventSender) {
    let mut line = String::new();
    let _ = BufReader::new(&stream).read_line(&mut line);
    let response = match serde_json::from_str::<Request>(&line) {
        Err(e) => Response::error(format!("bad request: {e}")),
        Ok(request) => {
            let (reply, rx) = mpsc::channel();
            sender.send(Event::Ipc { request, reply });
            rx.recv_timeout(REPLY_TIMEOUT).unwrap_or_else(|_| Response::error("the bar did not reply"))
        }
    };
    let _ = writeln!(&stream, "{}", serde_json::json!(response));
}

/// Sends one request and waits for the reply.
pub fn send(path: &Path, request: &Request) -> io::Result<Response> {
    let stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(REPLY_TIMEOUT + Duration::from_secs(1)))?;
    writeln!(&stream, "{}", serde_json::json!(request))?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    serde_json::from_str(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn socket(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("rb-{name}-{}.sock", std::process::id()))
    }

    #[test]
    fn request_json_shape() {
        let r: Request = serde_json::from_str(r#"{"cmd":"trigger","event":"x"}"#).unwrap();
        assert_eq!(r, Request::Trigger { event: "x".into(), env: BTreeMap::new() });
        assert_eq!(serde_json::json!(Request::Reload).to_string(), r#"{"cmd":"reload"}"#);
        assert_eq!(serde_json::json!(Response::ok()).to_string(), r#"{"ok":true}"#);
        assert_eq!(serde_json::json!(Response::error("e")).to_string(), r#"{"error":"e","ok":false}"#);
    }

    #[test]
    fn trigger_values_are_strings() {
        let r: Request = serde_json::from_str(r#"{"cmd":"trigger","event":"x","env":{"A":"1"}}"#).unwrap();
        assert_eq!(r, Request::Trigger { event: "x".into(), env: BTreeMap::from([("A".into(), "1".into())]) });
        assert!(serde_json::from_str::<Request>(r#"{"cmd":"trigger","event":"x","env":{"A":1}}"#).is_err());
    }

    #[test]
    fn round_trip_through_the_socket() {
        let path = socket("rt");
        let listener = bind(&path).unwrap();
        let (tx, rx) = mpsc::channel();
        serve(listener, EventSender::new(tx, Arc::new(|| {})));
        // A second daemon on the same socket is refused.
        assert_eq!(bind(&path).unwrap_err().kind(), io::ErrorKind::AddrInUse);

        let client = thread::spawn({
            let path = path.clone();
            move || send(&path, &Request::Reload).unwrap()
        });
        let Event::Ipc { request, reply } = rx.recv().unwrap() else { panic!("expected an IPC event") };
        assert_eq!(request, Request::Reload);
        reply.send(Response::ok()).unwrap();
        assert_eq!(client.join().unwrap(), Response::ok());

        // Malformed requests get an error reply without reaching the loop.
        let stream = UnixStream::connect(&path).unwrap();
        writeln!(&stream, "nonsense").unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        assert!(line.contains("bad request"));

        // If the loop drops the reply channel, the client still gets an answer.
        let client = thread::spawn({
            let path = path.clone();
            move || send(&path, &Request::Exit).unwrap()
        });
        drop(rx.recv().unwrap());
        assert_eq!(client.join().unwrap(), Response::error("the bar did not reply"));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn stale_socket_files_are_replaced() {
        let path = socket("stale");
        drop(UnixListener::bind(&path).unwrap());
        assert!(bind(&path).is_ok());
        std::fs::remove_file(&path).unwrap();
        assert_eq!(send(&path, &Request::Reload).unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn garbage_reply_is_an_error() {
        let path = socket("garbage");
        let listener = UnixListener::bind(&path).unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            writeln!(&stream, "not json").unwrap();
        });
        assert_eq!(send(&path, &Request::Reload).unwrap_err().kind(), io::ErrorKind::InvalidData);
        server.join().unwrap();
        std::fs::remove_file(&path).unwrap();
    }
}
