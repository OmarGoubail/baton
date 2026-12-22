//! AI briefs: a two-sentence summary of a PR and up to three places worth a look, each pinned to
//! a line. Written by `amp -x` in Baton's mirror of the repo, once per head commit.

use serde::{Deserialize, Serialize};

use crate::Pr;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Look {
    pub path: String,
    /// A line on the new side of the diff.
    pub line: u32,
    pub note: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Brief {
    pub summary: String,
    #[serde(default)]
    pub looks: Vec<Look>,
    #[serde(default)]
    pub head_sha: String,
    /// What to do with it: "approve" (safe without reading), "skim", or "read". Empty on old briefs.
    #[serde(default)]
    pub call: String,
    /// One sentence on why, naming the hard rule when one matched.
    #[serde(default)]
    pub why: String,
}

/// The models Settings offers for briefs, per provider: (value, label). Any other value can be typed in.
pub const AMP_MODELS: &[(&str, &str)] = &[
    ("anthropic/claude-sonnet-5-5", "Claude Sonnet 5.5"),
    ("anthropic/claude-haiku-5-5", "Claude Haiku 5.5"),
    ("deepseek/deepseek-v4.1-flash", "DeepSeek V4.1 Flash"),
    ("openai/gpt-6.2-sol", "GPT-6.2 Sol"),
    ("google-vertex/gemini-4-hydrogen", "Gemini 4 Hydrogen"),
    ("anthropic/claude-opus-5-5", "Claude Opus 5.5"),
];
pub const CLAUDE_MODELS: &[(&str, &str)] = &[("sonnet", "Sonnet"), ("haiku", "Haiku"), ("opus", "Opus")];

/// Who writes briefs ("amp", "claude" or "off") and with which model. Sonnet by default.
pub fn brief_model() -> (String, String) {
    let provider = crate::db::setting("brief_provider").unwrap_or_else(|| "amp".into());
    let model = crate::db::setting("brief_model").unwrap_or_else(|| if provider == "claude" { "sonnet" } else { "anthropic/claude-sonnet-5-5" }.into());
    (provider, model)
}

/// What makes a PR need a person, for the brief's call. Settings changes it, for example to
/// point at your repo's own review guide (`git show main:docs/review.md`).
pub const DEFAULT_RULES: &str = "Hard rules: a PR always needs a person when it changes a database migration or schema, \
authentication or permissions, billing or payments, CI or deploy config, secrets, personal data, or writes or deletes \
data in bulk.";

pub fn review_rules() -> String {
    crate::db::setting("review_rules").filter(|r| !r.trim().is_empty()).unwrap_or_else(|| DEFAULT_RULES.into())
}

pub fn load_brief(pr: &Pr) -> Option<Brief> {
    crate::db::brief(pr)
}

/// The prompt a brief agent runs with, in Baton's mirror of the repo (`mirror::path()`).
pub fn brief_prompt(pr: &Pr) -> Result<String, String> {
    let base = crate::mirror::merge_base(pr).ok_or("the PR isn't in Baton's mirror yet")?;
    Ok(format!(
        "You write a review brief for a busy engineer on the same team. Read-only: do not edit files, commit, push, \
         comment on GitHub, or start other threads.\n\n\
         PR #{n} by {author}: {title}\n{url}\nYou are in a bare git mirror of the repo. `git diff {base} {sha}` is the \
         PR's full diff; read it, and read the code around the changed lines where you need context with \
         `git show {sha}:<path>` (the PR's files) or `git show {base}:<path>` (before it). Don't fetch.\n\n\
         Answer with only one JSON object and nothing else:\n\
         {{\"summary\": \"two plain sentences: what the PR changes and why\", \
         \"looks\": [{{\"path\": \"repo-relative path\", \"line\": <a line number on the new side of the diff, inside a hunk>, \
         \"note\": \"one sentence: what could be wrong or deserves a human look, and why\"}}]}}\n\
         Give at most three looks, most important first, and only ones a careful reviewer would want to see. \
         An empty list is fine when nothing stands out.\n\n\
         Also add \"call\" and \"why\" to the object: what the reviewer should do. Judge it by these review rules:\n\
         {rules}\n\n\
         \"call\" is \"approve\" when no hard rule matches and you found nothing worth a look, so the reviewer \
         can approve from this brief alone; \"skim\" when it is low risk but deserves a glance; \"read\" when a \
         hard rule matches or the PR makes a decision a person should own. \
         \"why\" is one plain sentence saying why, naming the hard rule when one matched.",
        rules = review_rules(),
        n = pr.number,
        author = pr.author,
        title = pr.title,
        url = pr.url,
        sha = pr.head_sha,
    ))
}

/// Writes a PR's brief with the agent Settings chose, running in Baton's mirror.
pub fn write_brief(pr: &Pr) -> Result<Brief, String> {
    if crate::demo::on() {
        return Err("The demo writes no briefs".into());
    }
    let prompt = brief_prompt(pr)?;
    let title = format!("Baton brief #{}", pr.number);
    let limit = std::time::Duration::from_secs(15 * 60);
    let (provider, model) = brief_model();
    let text = match provider.as_str() {
        "off" => return Err("briefs are off in Settings".into()),
        "claude" => crate::amp::ask_claude(&prompt, &model, &crate::mirror::path(), limit)?,
        _ => crate::amp::ask(&prompt, &title, (!model.is_empty()).then_some(model.as_str()), &crate::mirror::path(), limit)?,
    };
    save_brief(pr, &text)
}

/// Reads a brief agent's answer, keeps at most three looks, and saves it for the PR's head.
pub fn save_brief(pr: &Pr, text: &str) -> Result<Brief, String> {
    let (start, end) = (text.find('{').ok_or("no JSON in the brief")?, text.rfind('}').ok_or("no JSON in the brief")?);
    let mut b: Brief = serde_json::from_str(&text[start..=end]).map_err(|e| format!("brief JSON: {e}"))?;
    b.head_sha = pr.head_sha.clone();
    b.looks.truncate(3);
    crate::db::put_brief(pr.number, &b)?;
    Ok(b)
}
