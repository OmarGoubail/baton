//! Ask: questions about a PR, scoped to some lines, a file or the whole PR, answered by the
//! brief model in Baton's mirror of the repo. Answers stay private to you; nothing is posted.

use crate::Pr;

/// What a question is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Lines { path: String, start: u32, end: u32 },
    File { path: String },
    Pr,
}

impl Scope {
    pub fn label(&self) -> String {
        let name = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
        match self {
            Scope::Lines { path, start, end } if start == end => format!("{}:{start}", name(path)),
            Scope::Lines { path, start, end } => format!("{}:{start}–{end}", name(path)),
            Scope::File { path } => name(path),
            Scope::Pr => "the whole PR".into(),
        }
    }

    fn describe(&self) -> String {
        match self {
            Scope::Lines { path, start, end } => format!("lines {start}-{end} of `{path}` as the PR leaves them"),
            Scope::File { path } => format!("the PR's changes to `{path}`"),
            Scope::Pr => "the whole PR".into(),
        }
    }
}

/// Answers `question` about `scope`, given the questions and answers before it in this chat.
pub fn ask(pr: &Pr, scope: &Scope, history: &[(String, String)], question: &str) -> Result<String, String> {
    if crate::demo::on() { return Ok(crate::demo::ANSWER.into()); }
    let base = crate::mirror::merge_base(pr).ok_or("the PR isn't in Baton's mirror yet")?;
    let mut earlier = String::new();
    for (q, a) in history {
        earlier.push_str(&format!("Q: {q}\nA: {a}\n\n"));
    }
    if !earlier.is_empty() {
        earlier = format!("The conversation so far:\n\n{earlier}");
    }
    let prompt = format!(
        "You help a reviewer understand a PR. Read-only: do not edit files, commit, push, comment on \
         GitHub, or start other threads.\n\n\
         PR #{n} by {author}: {title}\n{url}\nYou are in a bare git mirror of the repo. `git diff {base} {sha}` is \
         the PR's diff; read the code around it with `git show {sha}:<path>` (after) or `git show {base}:<path>` \
         (before), and `git grep -n <pattern> {sha}` to find callers. Don't fetch.\n\n\
         The question is about {scope}.\n\n{earlier}Question: {question}\n\n\
         Answer in short Markdown, plainly, for an engineer. Every claim about code cites where it is, as \
         `path:line` in backticks with the repo-relative path and a line number at the PR's head, so the \
         reviewer can jump there. Say when something is your inference rather than what the code shows. \
         Reply with only the answer.",
        n = pr.number,
        author = pr.author,
        title = pr.title,
        url = pr.url,
        sha = pr.head_sha,
        scope = scope.describe(),
    );
    let limit = std::time::Duration::from_secs(10 * 60);
    let (provider, model) = crate::brief_model();
    let text = match provider.as_str() {
        "claude" => crate::amp::ask_claude(&prompt, &model, &crate::mirror::path(), limit)?,
        "off" => crate::amp::ask(&prompt, &format!("Baton ask #{}", pr.number), None, &crate::mirror::path(), limit)?,
        _ => crate::amp::ask(&prompt, &format!("Baton ask #{}", pr.number), (!model.is_empty()).then_some(model.as_str()), &crate::mirror::path(), limit)?,
    };
    Ok(text.trim().to_string())
}

/// Turns each `` `path:line` `` in an answer into a `baton:path:line` link Baton can jump to.
pub fn link_citations(answer: &str) -> String {
    let mut out = String::with_capacity(answer.len());
    let mut parts = answer.split('`');
    if let Some(first) = parts.next() {
        out.push_str(first);
    }
    let mut inside = true;
    for part in parts {
        if inside && citation(part).is_some() {
            let short = part.rsplit('/').next().unwrap_or(part);
            out.push_str(&format!("[`{short}`](baton:{part})"));
        } else if inside {
            out.push('`');
            out.push_str(part);
            out.push('`');
        } else {
            out.push_str(part);
        }
        inside = !inside;
    }
    // An unclosed backtick: put it back as it was.
    if !inside && answer.matches('`').count() % 2 == 1 {
        return answer.to_string();
    }
    out
}

/// The path and first line of a citation such as `api/lib/x.ex:42` or `x.ex:42-50`.
pub fn citation(s: &str) -> Option<(String, u32)> {
    let s = s.trim().trim_start_matches("baton:");
    let (path, lines) = s.rsplit_once(':')?;
    let line: u32 = lines.split(['-', '–']).next()?.parse().ok()?;
    let ok = !path.is_empty() && path.contains('.') && path.chars().all(|c| c.is_alphanumeric() || "/._-".contains(c));
    (ok && line > 0).then(|| (path.to_string(), line))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_only_code_spans_that_cite_lines() {
        let a = "See `api/lib/x.ex:42-50` and `Repo.get/2`, not `foo:bar`.";
        assert_eq!(link_citations(a), "See [`x.ex:42-50`](baton:api/lib/x.ex:42-50) and `Repo.get/2`, not `foo:bar`.");
        assert_eq!(citation("baton:api/lib/x.ex:42-50"), Some(("api/lib/x.ex".into(), 42)));
        assert_eq!(link_citations("one ` stray"), "one ` stray");
    }
}
