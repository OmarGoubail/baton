//! The actions Baton takes after you press ⌘Enter on a draft. Nothing here runs on its own.

use std::process::Command;

use crate::{Action, Item};

fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(cmd).args(args).output().map_err(|e| format!("{cmd}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(format!("{cmd}: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// Opens a link. Amp thread links open in the Amp app when it's installed.
pub fn open(url: &str) {
    let app = cfg!(target_os = "macos") && std::path::Path::new("/Applications/Amp.app").exists();
    let amp = |u: &str| {
        let q: String = u.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        format!("amp://open?url={q}")
    };
    let url = if app && url.starts_with("https://ampcode.com/threads/") { amp(url) } else { url.to_string() };
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = Command::new(opener).arg(url).spawn();
}

fn copy(text: &str) -> Result<(), String> {
    use std::io::Write;
    let mut child = Command::new(if cfg!(target_os = "macos") { "pbcopy" } else { "wl-copy" })
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    child.stdin.take().ok_or("no stdin")?.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    child.wait().map_err(|e| e.to_string())?;
    Ok(())
}

/// The Slack channel review asks go to, by name. Settings changes it.
pub fn slack_channel() -> String {
    crate::db::setting("slack_channel").unwrap_or_default()
}

/// Calls a tool on the Slack MCP server mcporter is already signed in to.
fn mcporter(tool: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
    let out = run("npx", &["-y", "mcporter", "call", &format!("slack.{tool}"), "--args", &args.to_string(), "--output", "json", "--no-oauth"])?;
    serde_json::from_str(&out).map_err(|_| format!("mcporter: {out}"))
}

/// Finds a channel's ID by name once, then remembers it.
fn channel_id(name: &str) -> Result<String, String> {
    let key = format!("slack_id:{name}");
    if let Some(id) = crate::db::setting(&key) {
        return Ok(id);
    }
    let found = mcporter("slack_search_channels", serde_json::json!({ "query": name }))?;
    let results = found["results"].as_str().unwrap_or_default();
    let id = results
        .find(&format!("Name: #{name}\n"))
        .and_then(|at| results[at..].split("archives/").nth(1))
        .and_then(|rest| rest.split(')').next())
        .ok_or(format!("No Slack channel named #{name}"))?
        .to_string();
    crate::db::set_setting(&key, &id);
    Ok(id)
}

/// Posts to the Slack channel through mcporter. When that fails, copies the message and opens Slack.
fn slack(text: &str) -> Result<String, String> {
    let name = slack_channel();
    if name.is_empty() {
        return Err("Set a review channel in Settings → Repository".into());
    }
    let sent = channel_id(&name).and_then(|id| mcporter("slack_send_message", serde_json::json!({ "channel_id": id, "message": text })));
    match sent {
        Ok(_) => Ok(format!("Posted to #{name}")),
        Err(e) => {
            copy(text)?;
            open("slack://open");
            Err(format!("{e}. Copied the message and opened Slack instead"))
        }
    }
}

/// How a review ends.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Comment,
    Approve,
    RequestChanges,
}

/// Submits a review on GitHub with `body`; an approval may have none.
pub fn review(item: &Item, verdict: Verdict, body: &str) -> Result<String, String> {
    if crate::demo::on() { return Ok(crate::demo::NOT_SENT.into()); }
    let n = item.pr.number.to_string();
    let (flag, done) = match verdict {
        Verdict::Comment => ("--comment", "Reviewed"),
        Verdict::Approve => ("--approve", "Approved"),
        Verdict::RequestChanges => ("--request-changes", "Requested changes on"),
    };
    let repo = crate::repo();
    let mut args = vec!["pr", "review", &n, "-R", &repo, flag];
    if !body.trim().is_empty() || verdict != Verdict::Approve {
        args.extend(["--body", body]);
    }
    run("gh", &args)?;
    Ok(format!("{done} #{}", item.pr.number))
}

/// Merges the PR on GitHub, only if its head is still the commit Baton showed you. A squash
/// takes the draft's first line as the commit title and the rest as its body.
/// With `auto`, GitHub merges once the required checks and reviews pass (at once if they
/// already have).
pub fn merge(item: &Item, squash: bool, auto: bool, text: &str) -> Result<String, String> {
    if crate::demo::on() { return Ok(crate::demo::NOT_SENT.into()); }
    let n = item.pr.number.to_string();
    let repo = crate::repo();
    let mut args = vec!["pr", "merge", &n, "-R", &repo, if squash { "--squash" } else { "--rebase" }, "--match-head-commit", &item.pr.head_sha];
    if auto {
        args.push("--auto");
    }
    let (subject, body) = text.trim().split_once('\n').unwrap_or((text.trim(), ""));
    if squash && !subject.trim().is_empty() {
        args.extend(["--subject", subject.trim()]);
    }
    if squash && !body.trim().is_empty() {
        args.extend(["--body", body.trim()]);
    }
    run("gh", &args)?;
    if auto {
        return Ok(format!("#{} merges into {} when CI passes", item.pr.number, item.pr.base));
    }
    Ok(format!("Merged #{} into {}", item.pr.number, item.pr.base))
}

/// Closes the PR without merging it. Its branch stays, so it can be reopened.
pub fn close(item: &Item) -> Result<String, String> {
    if crate::demo::on() { return Ok(crate::demo::NOT_SENT.into()); }
    let n = item.pr.number.to_string();
    let repo = crate::repo();
    run("gh", &["pr", "close", &n, "-R", &repo])?;
    Ok(format!("Closed #{}", item.pr.number))
}

/// Sends `text` to a thread on its own executor, as if you typed it there.
pub fn to_thread(id: &str, title: &str, text: &str) -> Result<String, String> {
    if crate::demo::on() { return Ok(crate::demo::NOT_SENT.into()); }
    crate::amp::send(id, text)?;
    Ok(format!("Sent to {title}"))
}

/// Sends `text`, the draft as you left it, for the item's action.
pub fn send(item: &Item, text: &str) -> Result<String, String> {
    if crate::demo::on() { return Ok(crate::demo::NOT_SENT.into()); }
    match item.action {
        Some(Action::AskSlackReview) => slack(text),
        Some(Action::SendFailures | Action::AskRebase | Action::SendComments) => {
            let t = item.thread.as_ref().ok_or("This PR has no linked thread")?;
            // Runs the message on the thread's own executor, as if you typed it there.
            crate::amp::send(&t.id, text)?;
            Ok(format!("Sent to {}", t.title))
        }
        Some(Action::StartReview | Action::Merge) | None => {
            open(&item.pr.url);
            Ok("Opened on GitHub".into())
        }
    }
}
