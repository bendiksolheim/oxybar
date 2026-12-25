//! Runs shell commands off the main thread and posts their output back as events.

use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::event::{Event, EventSender};

/// Runs `cmd` with `shell -c` on a background thread, then posts [`Event::ProcessDone`]. After
/// `timeout` the command and everything it started are killed, and the status is `-1`.
///
/// A command is done when it has exited and nothing it started still holds its output open, so
/// one that leaves a program running in the background must redirect that program's output.
pub fn spawn(shell: &str, id: u64, cmd: &str, timeout: Duration, sender: EventSender) -> thread::JoinHandle<()> {
    let shell = shell.to_owned();
    let cmd = cmd.to_owned();
    thread::spawn(move || {
        let (status, stdout) =
            run(&shell, &cmd, timeout).unwrap_or_else(|e| (-1, format!("failed to run {shell}: {e}")));
        sender.send(Event::ProcessDone { id, status, stdout });
    })
}

fn run(shell: &str, cmd: &str, timeout: Duration) -> std::io::Result<(i32, String)> {
    // A process group of its own, so a timeout reaches the whole pipeline.
    let child = Command::new(shell)
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .process_group(0)
        .spawn()?;
    let group = child.id() as i32;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || tx.send(child.wait_with_output()));
    let Ok(output) = rx.recv_timeout(timeout) else {
        tracing::warn!(cmd, ?timeout, "command timed out");
        // SAFETY: `kill` has no memory effects; the group is the one created above.
        unsafe { libc::kill(-group, libc::SIGKILL) };
        return Ok((-1, String::new()));
    };
    output.map(|o| (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Instant;

    fn run(shell: &str, cmd: &str, timeout: f64) -> (u64, i32, String) {
        let (tx, rx) = mpsc::channel();
        let sender = EventSender::new(tx, Arc::new(|| {}));
        spawn(shell, 9, cmd, Duration::from_secs_f64(timeout), sender).join().unwrap();
        let Event::ProcessDone { id, status, stdout } = rx.recv().unwrap() else { panic!("expected ProcessDone") };
        (id, status, stdout)
    }

    #[test]
    fn captures_output_and_status() {
        assert_eq!(run("/bin/sh", "echo hi; exit 3", 10.0), (9, 3, "hi\n".into()));
        assert_eq!(run("/bin/sh", "kill -9 $$", 10.0).1, -1);
        let (_, status, out) = run("/nonexistent/shell", "true", 10.0);
        assert_eq!(status, -1);
        assert!(out.starts_with("failed to run /nonexistent/shell"));
    }

    #[test]
    fn a_timeout_kills_the_whole_pipeline() {
        let file = std::env::temp_dir().join(format!("oxybar-timeout-{}", std::process::id()));
        let started = Instant::now();
        let cmd = format!("(sleep 1; touch {}) | cat", file.display());
        assert_eq!(run("/bin/sh", &cmd, 0.1), (9, -1, String::new()));
        assert!(started.elapsed() < Duration::from_secs(1));
        thread::sleep(Duration::from_millis(1300));
        assert!(!file.exists());
    }
}
