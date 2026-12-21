//! Runs shell commands off the main thread and posts their output back as events.

use std::process::{Command, Stdio};
use std::thread;

use crate::event::{Event, EventSender};

/// Runs `cmd` with `shell -c` on a background thread, then posts [`Event::ProcessDone`].
pub fn spawn(shell: &str, id: u64, cmd: &str, sender: EventSender) -> thread::JoinHandle<()> {
    let shell = shell.to_owned();
    let cmd = cmd.to_owned();
    thread::spawn(move || {
        let output = Command::new(&shell).arg("-c").arg(&cmd).stdin(Stdio::null()).stderr(Stdio::inherit()).output();
        let (status, stdout) = match output {
            Ok(o) => (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned()),
            Err(e) => (-1, format!("failed to run {shell}: {e}")),
        };
        sender.send(Event::ProcessDone { id, status, stdout });
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, mpsc};

    fn run(shell: &str, cmd: &str) -> (u64, i32, String) {
        let (tx, rx) = mpsc::channel();
        spawn(shell, 9, cmd, EventSender::new(tx, Arc::new(|| {}))).join().unwrap();
        let Event::ProcessDone { id, status, stdout } = rx.recv().unwrap() else { panic!("expected ProcessDone") };
        (id, status, stdout)
    }

    #[test]
    fn captures_output_and_status() {
        assert_eq!(run("/bin/sh", "echo hi; exit 3"), (9, 3, "hi\n".into()));
        assert_eq!(run("/bin/sh", "kill -9 $$").1, -1);
        let (_, status, out) = run("/nonexistent/shell", "true");
        assert_eq!(status, -1);
        assert!(out.starts_with("failed to run /nonexistent/shell"));
    }
}
