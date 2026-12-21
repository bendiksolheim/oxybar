//! Command-line parsing and the client side of the CLI.
//!
//! With no arguments (or only `--config`) the binary runs the bar. With a command it acts as a
//! client: it sends one message to the running bar and prints the reply.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::ipc::{self, Request};

pub const USAGE: &str = "\
usage:
  rustybar [--config <file>]           run the bar
  rustybar trigger <event> [KEY=VALUE]...   fire an event
  rustybar reload                      reload the config file
  rustybar exit                        stop the bar
  rustybar --help | --version";

#[derive(Debug, Clone, PartialEq)]
pub enum Cli {
    Daemon { config: Option<PathBuf> },
    Client(Request),
    Help,
    Version,
}

/// Parses `KEY=VALUE` arguments. Values are always strings.
fn pairs(args: &[String]) -> Result<BTreeMap<String, serde_json::Value>, String> {
    args.iter()
        .map(|a| match a.split_once('=') {
            Some((k, v)) if !k.is_empty() => Ok((k.to_owned(), serde_json::json!(v))),
            _ => Err(format!("expected KEY=VALUE, got '{a}'")),
        })
        .collect()
}

pub fn parse(args: &[String]) -> Result<Cli, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        [] => Ok(Cli::Daemon { config: None }),
        ["--config", path] | ["-c", path] => Ok(Cli::Daemon { config: Some(PathBuf::from(path)) }),
        ["--help" | "-h" | "help"] => Ok(Cli::Help),
        ["--version" | "-v"] => Ok(Cli::Version),
        ["trigger", event, ..] => {
            Ok(Cli::Client(Request::Trigger { event: (*event).to_owned(), env: pairs(&args[2..])? }))
        }
        ["reload"] => Ok(Cli::Client(Request::Reload)),
        ["exit"] => Ok(Cli::Client(Request::Exit)),
        _ => Err(format!("invalid arguments: {}\n{USAGE}", args.join(" "))),
    }
}

/// Sends `request` to the bar at `socket`, reporting any error. Returns the exit code.
pub fn run_client(socket: &Path, request: &Request, err: &mut dyn Write) -> i32 {
    match ipc::send(socket, request) {
        Ok(r) if r.ok => 0,
        Ok(r) => {
            let _ = writeln!(err, "rustybar: {}", r.error.unwrap_or_default());
            1
        }
        Err(e) => {
            let _ = writeln!(err, "rustybar: could not reach the bar at {}: {e}", socket.display());
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Event, EventSender};
    use crate::ipc::Response;
    use serde_json::json;
    use std::sync::{Arc, mpsc};

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn commands() {
        assert_eq!(parse(&[]), Ok(Cli::Daemon { config: None }));
        assert_eq!(parse(&args("--config /a")), Ok(Cli::Daemon { config: Some("/a".into()) }));
        assert_eq!(parse(&args("-c /b")), Ok(Cli::Daemon { config: Some("/b".into()) }));
        assert_eq!(parse(&args("--help")), Ok(Cli::Help));
        assert_eq!(parse(&args("--version")), Ok(Cli::Version));
        assert_eq!(
            parse(&args("trigger ev A=1 B=x")),
            Ok(Cli::Client(Request::Trigger {
                event: "ev".into(),
                env: BTreeMap::from([("A".into(), json!("1")), ("B".into(), json!("x"))])
            }))
        );
        assert!(parse(&args("query bar")).unwrap_err().starts_with("invalid arguments: query bar"));
        assert_eq!(parse(&args("reload")), Ok(Cli::Client(Request::Reload)));
        assert_eq!(parse(&args("exit")), Ok(Cli::Client(Request::Exit)));
        assert!(parse(&args("set clock width=1")).unwrap_err().starts_with("invalid arguments: set clock"));
        assert_eq!(parse(&args("trigger e nokey")), Err("expected KEY=VALUE, got 'nokey'".into()));
        assert_eq!(parse(&args("trigger e =v")), Err("expected KEY=VALUE, got '=v'".into()));
    }

    fn serve_once(name: &str, response: Response) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("rb-cli-{name}-{}.sock", std::process::id()));
        let listener = ipc::bind(&path).unwrap();
        let (tx, rx) = mpsc::channel();
        ipc::serve(listener, EventSender::new(tx, Arc::new(|| {})));
        std::thread::spawn(move || {
            let Ok(Event::Ipc { reply, .. }) = rx.recv() else { return };
            reply.send(response).unwrap();
        });
        path
    }

    #[test]
    fn client_output_and_exit_codes() {
        let run = |path: &Path| {
            let mut err = Vec::new();
            let code = run_client(path, &Request::Reload, &mut err);
            (code, String::from_utf8(err).unwrap())
        };
        let p = serve_once("ok", Response::ok());
        assert_eq!(run(&p), (0, String::new()));
        let p = serve_once("err", Response::error("boom"));
        assert_eq!(run(&p), (1, "rustybar: boom\n".into()));
        let missing = std::env::temp_dir().join("rb-cli-missing.sock");
        let (code, err) = run(&missing);
        assert_eq!(code, 1);
        assert!(err.starts_with("rustybar: could not reach the bar at"));
    }
}
