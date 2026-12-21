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
use crate::value::Value;

pub const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    /// Fire an event, with optional environment for its subscribers.
    Trigger {
        event: String,
        #[serde(default)]
        env: BTreeMap<String, serde_json::Value>,
    },
    /// Set properties on an item (or `bar` / `default`).
    Set {
        item: String,
        props: BTreeMap<String, serde_json::Value>,
    },
    /// Read state: `bar`, `items`, `displays`, `events` or an item name.
    Query {
        #[serde(default)]
        what: Option<String>,
    },
    Reload,
    Exit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    pub fn ok(data: Option<serde_json::Value>) -> Self {
        Response { ok: true, data, error: None }
    }

    pub fn error(msg: impl Into<String>) -> Self {
        Response { ok: false, data: None, error: Some(msg.into()) }
    }
}

/// Converts a JSON scalar into a property value.
pub fn json_to_value(key: &str, v: &serde_json::Value) -> Result<Value, String> {
    match v {
        serde_json::Value::Null => Ok(Value::Nil),
        serde_json::Value::Bool(b) => Ok(Value::Bool(*b)),
        serde_json::Value::Number(n) => Ok(Value::Number(n.as_f64().unwrap_or(f64::NAN))),
        serde_json::Value::String(s) => Ok(Value::Str(s.clone())),
        _ => Err(format!("'{key}': expected a string, number or boolean")),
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
        let q: Request = serde_json::from_str(r#"{"cmd":"query"}"#).unwrap();
        assert_eq!(q, Request::Query { what: None });
        assert_eq!(serde_json::json!(Request::Reload).to_string(), r#"{"cmd":"reload"}"#);
        assert_eq!(serde_json::json!(Response::ok(None)).to_string(), r#"{"ok":true}"#);
        assert_eq!(serde_json::json!(Response::error("e")).to_string(), r#"{"error":"e","ok":false}"#);
    }

    #[test]
    fn json_values() {
        use serde_json::json;
        assert_eq!(json_to_value("k", &json!(null)), Ok(Value::Nil));
        assert_eq!(json_to_value("k", &json!(true)), Ok(Value::Bool(true)));
        assert_eq!(json_to_value("k", &json!(1.5)), Ok(Value::Number(1.5)));
        assert_eq!(json_to_value("k", &json!("s")), Ok(Value::from("s")));
        assert_eq!(json_to_value("k", &json!([1])), Err("'k': expected a string, number or boolean".into()));
        let huge: serde_json::Value = serde_json::from_str("1e400").unwrap_or(json!(null));
        assert!(json_to_value("k", &huge).is_ok());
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
            move || send(&path, &Request::Query { what: Some("bar".into()) }).unwrap()
        });
        let Event::Ipc { request, reply } = rx.recv().unwrap() else { panic!("expected an IPC event") };
        assert_eq!(request, Request::Query { what: Some("bar".into()) });
        reply.send(Response::ok(Some(serde_json::json!(1)))).unwrap();
        assert_eq!(client.join().unwrap(), Response::ok(Some(serde_json::json!(1))));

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
