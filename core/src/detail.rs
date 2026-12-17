//! What the PR page loads on open, beyond the sync: review comments, and posting one.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Pr, REPO};

/// The head commit's checks, failures first, from `gh pr checks`.
pub fn checks(pr: &Pr) -> Result<Vec<crate::Check>, String> {
    if crate::demo::on() { return Ok(crate::demo::checks(pr.number)); }
    let n = pr.number.to_string();
    // `gh pr checks` exits 8 while checks are pending and 1 when some fail, with the JSON still printed.
    let out = std::process::Command::new("gh")
        .args(["pr", "checks", &n, "-R", &REPO.to_string(), "--json", "name,bucket,link,description"])
        .output()
        .map_err(|e| format!("gh: {e}"))?;
    let v: Vec<Value> = serde_json::from_slice(&out.stdout).map_err(|_| String::from_utf8_lossy(&out.stderr).trim().to_string())?;
    let mut cs: Vec<crate::Check> = v
        .iter()
        .map(|c| crate::Check {
            name: c["name"].as_str().unwrap_or_default().into(),
            state: match c["bucket"].as_str() {
                Some("pass" | "skipping") => "pass",
                Some("fail" | "cancel") => "fail",
                _ => "pending",
            }
            .into(),
            url: c["link"].as_str().unwrap_or_default().into(),
            summary: c["description"].as_str().unwrap_or_default().into(),
        })
        .collect();
    cs.sort_by_key(|c| match c.state.as_str() { "fail" => 0, "pending" => 1, _ => 2 });
    Ok(cs)
}

/// A review comment on a line of the diff.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Comment {
    pub id: u64,
    pub author: String,
    pub body: String,
    pub path: String,
    /// A line on the new side, or 0 when GitHub no longer places it (outdated).
    pub line: u32,
    /// The line it was written on, which stays when a later push outdates it.
    #[serde(default)]
    pub original_line: u32,
    /// The comment this one replies to, 0 for the first in a thread.
    pub reply_to: u64,
    pub created_at: String,
    /// For a review in the conversation: APPROVED, CHANGES_REQUESTED or COMMENTED. Empty for comments.
    #[serde(default)]
    pub state: String,
}

/// The PR's review comments, oldest first.
pub fn comments(pr: &Pr) -> Result<Vec<Comment>, String> {
    if crate::demo::on() { return Ok(crate::demo::comments("comments", pr.number)); }
    let raw = crate::github::gh_api(&["api", "--paginate", &format!("repos/{REPO}/pulls/{}/comments?per_page=100", pr.number)])?;
    // `--paginate` prints one JSON array per page.
    let mut out = Vec::new();
    let mut de = serde_json::Deserializer::from_str(&raw).into_iter::<Vec<Value>>();
    while let Some(Ok(page)) = de.next() {
        out.extend(page.iter().map(|c| Comment {
            id: c["id"].as_u64().unwrap_or(0),
            author: c["user"]["login"].as_str().unwrap_or_default().to_string(),
            body: c["body"].as_str().unwrap_or_default().to_string(),
            path: c["path"].as_str().unwrap_or_default().to_string(),
            line: c["line"].as_u64().unwrap_or(0) as u32,
            original_line: c["original_line"].as_u64().unwrap_or(0) as u32,
            reply_to: c["in_reply_to_id"].as_u64().unwrap_or(0),
            created_at: c["created_at"].as_str().unwrap_or_default().to_string(),
            state: String::new(),
        }));
    }
    Ok(out)
}

/// The PR's conversation, oldest first: its top-level comments and the reviews that say
/// something (a verdict or a body). Reviews that only carry line comments are left out.
pub fn conversation(pr: &Pr) -> Result<Vec<Comment>, String> {
    if crate::demo::on() { return Ok(crate::demo::comments("conversation", pr.number)); }
    let pages = |path: String| -> Result<Vec<Value>, String> {
        let raw = crate::github::gh_api(&["api", "--paginate", &path])?;
        Ok(serde_json::Deserializer::from_str(&raw).into_iter::<Vec<Value>>().map_while(Result::ok).flatten().collect())
    };
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let mut out: Vec<Comment> = pages(format!("repos/{REPO}/issues/{}/comments?per_page=100", pr.number))?
        .iter()
        .map(|c| Comment { id: c["id"].as_u64().unwrap_or(0), author: s(&c["user"]["login"]), body: s(&c["body"]), created_at: s(&c["created_at"]), ..Default::default() })
        .collect();
    out.extend(
        pages(format!("repos/{REPO}/pulls/{}/reviews?per_page=100", pr.number))?
            .iter()
            .filter(|r| r["state"] != "COMMENTED" || !s(&r["body"]).trim().is_empty())
            .map(|r| Comment { id: r["id"].as_u64().unwrap_or(0), author: s(&r["user"]["login"]), body: s(&r["body"]), created_at: s(&r["submitted_at"]), state: s(&r["state"]), ..Default::default() }),
    );
    out.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    Ok(out)
}

/// Posts a single review comment on a new-side line. Only runs after ⌘Enter on its draft.
/// `start` below `line` makes it a comment on lines `start` to `line`.
pub fn post_comment(pr: &Pr, path: &str, start: u32, line: u32, body: &str) -> Result<String, String> {
    if crate::demo::on() { return Ok(crate::demo::NOT_SENT.into()); }
    let start_line = format!("start_line={start}");
    let mut args = vec![
        "api", "-X", "POST"];
    let url = format!("repos/{REPO}/pulls/{}/comments", pr.number);
    let (b, c, p, l) = (format!("body={body}"), format!("commit_id={}", pr.head_sha), format!("path={path}"), format!("line={line}"));
    args.extend([url.as_str(), "-f", &b, "-f", &c, "-f", &p, "-F", &l, "-f", "side=RIGHT"]);
    if start > 0 && start < line {
        args.extend(["-F", &start_line, "-f", "start_side=RIGHT"]);
    }
    crate::github::gh_api(&args)?;
    Ok(format!("Commented on {path}:{line} in #{}", pr.number))
}

/// Replaces the PR's description. Only runs after ⌘Enter on its draft.
pub fn edit_body(pr: &Pr, body: &str) -> Result<String, String> {
    if crate::demo::on() { return Ok(crate::demo::NOT_SENT.into()); }
    let b = format!("body={body}");
    crate::github::gh_api(&["api", "-X", "PATCH", &format!("repos/{REPO}/pulls/{}", pr.number), "-f", &b])?;
    Ok(format!("Updated the description of #{}", pr.number))
}

/// Adds a comment to the PR's conversation. Only runs after ⌘Enter on its draft.
pub fn post_note(pr: &Pr, body: &str) -> Result<String, String> {
    if crate::demo::on() { return Ok(crate::demo::NOT_SENT.into()); }
    let b = format!("body={body}");
    crate::github::gh_api(&["api", "-X", "POST", &format!("repos/{REPO}/issues/{}/comments", pr.number), "-f", &b])?;
    Ok(format!("Commented on #{}", pr.number))
}

/// Where an edited comment lives on GitHub.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    /// A comment in the conversation.
    Conversation,
    /// A review's own text.
    Review,
    /// A comment on lines of the diff.
    Line,
}

/// Replaces the text of one of your comments. Only runs after ⌘Enter on its draft.
pub fn edit_comment(pr: &Pr, place: Place, id: u64, body: &str) -> Result<String, String> {
    if crate::demo::on() { return Ok(crate::demo::NOT_SENT.into()); }
    let b = format!("body={body}");
    let (method, path) = match place {
        Place::Conversation => ("PATCH", format!("repos/{REPO}/issues/comments/{id}")),
        Place::Review => ("PUT", format!("repos/{REPO}/pulls/{}/reviews/{id}", pr.number)),
        Place::Line => ("PATCH", format!("repos/{REPO}/pulls/comments/{id}")),
    };
    crate::github::gh_api(&["api", "-X", method, &path, "-f", &b])?;
    Ok(format!("Edited your comment on #{}", pr.number))
}
