//! Running Amp turns from Baton. `amp -x` can stay running after its turn ends, so Baton reads
//! the thread ID from the first stream event, then watches the thread itself.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

/// Starts `amp <args> --stream-json` and returns the child and its thread ID.
fn start(args: &[&str], dir: Option<&std::path::Path>) -> Result<(Child, String), String> {
    let mut cmd = Command::new("amp");
    cmd.args(args).arg("--stream-json").stdin(Stdio::null()).stdout(Stdio::piped());
    // amp's errors go to amp.log, and the last line comes back when it fails to start.
    let log = crate::home().join("amp.log");
    let _ = std::fs::create_dir_all(crate::home());
    cmd.stderr(std::fs::File::create(&log).map(Stdio::from).unwrap_or_else(|_| Stdio::null()));
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    let mut child = cmd.spawn().map_err(|e| format!("amp: {e}"))?;
    let out = child.stdout.take().ok_or("amp: no stdout")?;
    let (tx, rx) = std::sync::mpsc::channel();
    // Keep reading to the end: tools run inside this process, and a closed pipe would kill it.
    std::thread::spawn(move || {
        let mut sent = false;
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if sent {
                continue;
            }
            if let Some(id) = serde_json::from_str::<Value>(&line).ok().and_then(|v| v["session_id"].as_str().map(String::from)) {
                let _ = tx.send(id);
                sent = true;
            }
        }
    });
    match rx.recv_timeout(Duration::from_secs(300)) {
        Ok(id) => Ok((child, id)),
        Err(_) => {
            let _ = child.kill();
            let last = std::fs::read_to_string(&log).unwrap_or_default().lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no output").to_string();
            Err(format!("amp didn't start a thread within 5 min: {last}"))
        }
    }
}

/// The agent's state and its reply to the last user message, if it has one.
fn reply(id: &str) -> Option<(String, Option<String>)> {
    let out = Command::new("amp").args(["threads", "export", id]).output().ok()?;
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    let state = v["meta"]["lastKnownAgentState"]["state"].as_str().unwrap_or_default().to_string();
    let msgs = v["messages"].as_array()?;
    let last_user = msgs.iter().rposition(|m| m["role"] == "user" && m["content"].as_array().is_some_and(|c| c.iter().any(|b| b["type"] == "text")))?;
    let text = msgs[last_user..]
        .iter()
        .filter(|m| m["role"] == "assistant")
        .last()
        .and_then(|m| m["content"].as_array())
        .map(|c| c.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n"))
        .filter(|t| !t.trim().is_empty());
    Some((state, text))
}

/// Runs a new `amp -x` thread to its end, returns the agent's final reply, and archives the
/// thread so one-off questions don't fill your thread list.
pub fn ask(prompt: &str, title: &str, model: Option<&str>, dir: &std::path::Path, limit: Duration) -> Result<String, String> {
    let mut args = vec!["-x", prompt, "--title", title];
    if let Some(m) = model {
        args.extend(["-m", m]);
    }
    let (mut child, id) = start(&args, Some(dir))?;
    let started = Instant::now();
    let result = loop {
        std::thread::sleep(Duration::from_secs(5));
        if let Some((state, Some(text))) = reply(&id) {
            if state == "idle" {
                break Ok(text);
            }
        }
        if started.elapsed() > limit {
            break Err(format!("no answer from {id} within {} min", limit.as_secs() / 60));
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    if result.is_ok() {
        let _ = Command::new("amp").args(["threads", "archive", &id]).output();
    }
    result
}

/// Sends a message to an existing thread on its own executor. Returns once Amp has taken it.
pub fn send(thread: &str, text: &str) -> Result<(), String> {
    // amp won't continue an archived thread, and you chose this one, so bring it back first.
    let _ = Command::new("amp").args(["threads", "archive", thread, "--unarchive"]).output();
    let (child, _) = start(&["threads", "continue", thread, "--orb-execute", "--execute", text], None)?;
    // The turn runs on the thread's executor; this process only delivered the message.
    std::thread::spawn(move || {
        let mut child = child;
        std::thread::sleep(Duration::from_secs(30));
        let _ = child.kill();
        let _ = child.wait();
    });
    Ok(())
}

/// Runs `claude -p` once in `dir`, allowed only git commands, and returns its reply.
pub fn ask_claude(prompt: &str, model: &str, dir: &std::path::Path, limit: Duration) -> Result<String, String> {
    let out_path = crate::home().join("claude-brief.out");
    let out = std::fs::File::create(&out_path).map_err(|e| e.to_string())?;
    let mut child = Command::new("claude")
        .args(["-p", prompt, "--model", model, "--allowedTools", "Bash(git:*)", "--output-format", "text"])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(out.try_clone().map_err(|e| e.to_string())?)
        .stderr(out)
        .spawn()
        .map_err(|e| format!("claude: {e}"))?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            let text = std::fs::read_to_string(&out_path).unwrap_or_default();
            let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no output");
            return if status.success() { Ok(text) } else { Err(format!("claude: {last}")) };
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            return Err(format!("no answer from claude within {} min", limit.as_secs() / 60));
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}
