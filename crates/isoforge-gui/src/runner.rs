//! Runs the privileged `isoforge write` helper and streams its events.
//!
//! The GUI never writes to a drive itself. When it is not already root, the
//! helper is started with `pkexec`, so the system asks for authorization once.

use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;

use isoforge_core::Event;

/// Messages from the helper, delivered to the UI thread in order.
pub enum Msg {
    Event(Event),
    /// A line that is not a JSON event (for example, a tool's own warning).
    Line(String),
    Stderr(String),
    /// The helper exited. `None` if it was killed by a signal.
    Exit(Option<i32>),
}

pub fn is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

/// The `isoforge` CLI next to this program, else from PATH.
fn helper_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("isoforge")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from("isoforge"))
}

/// Start `isoforge <args>` and return a channel of its messages.
pub fn spawn(args: &[String]) -> std::io::Result<Receiver<Msg>> {
    let helper = helper_path();
    let mut cmd = if is_root() {
        Command::new(&helper)
    } else {
        let mut c = Command::new("pkexec");
        c.arg(&helper);
        c
    };
    let mut child = cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let (tx, rx) = mpsc::channel();

    let stdout = child.stdout.take().expect("piped stdout");
    let tx_out = tx.clone();
    let out_thread = thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let msg = match serde_json::from_str::<Event>(&line) {
                Ok(e) => Msg::Event(e),
                Err(_) => Msg::Line(line),
            };
            if tx_out.send(msg).is_err() {
                break;
            }
        }
    });

    let mut stderr = child.stderr.take().expect("piped stderr");
    let tx_err = tx.clone();
    let err_thread = thread::spawn(move || {
        let mut text = String::new();
        let _ = stderr.read_to_string(&mut text);
        let _ = tx_err.send(Msg::Stderr(text));
    });

    // Wait for both readers before reaping, so `Exit` is always the last message.
    thread::spawn(move || {
        let _ = out_thread.join();
        let _ = err_thread.join();
        let code = child.wait().ok().and_then(|s| s.code());
        let _ = tx.send(Msg::Exit(code));
    });

    Ok(rx)
}
