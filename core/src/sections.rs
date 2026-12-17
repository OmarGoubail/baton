//! Sections: named groups of people whose open PRs Baton follows, like Graphite's or GitHub's
//! saved filters. You edit them in Settings; they live in `baton.db` under `sections`.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Section {
    pub id: String,
    pub name: String,
    /// GitHub logins.
    pub members: Vec<String>,
}

/// Your sections, none until you make one in Settings.
pub fn load() -> Vec<Section> {
    crate::db::setting("sections").and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

pub fn save(s: &[Section]) {
    crate::db::set_setting("sections", &serde_json::to_string(s).unwrap_or_default());
}

/// Everyone in any section but you, once each.
pub fn everyone(sections: &[Section], viewer: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in sections.iter().flat_map(|s| &s.members) {
        if !m.eq_ignore_ascii_case(viewer) && !out.iter().any(|o| o.eq_ignore_ascii_case(m)) {
            out.push(m.clone());
        }
    }
    out
}

/// The logins in a GitHub team of the repo's org.
pub fn team_members(slug: &str) -> Result<Vec<String>, String> {
    if crate::demo::on() { return Ok(crate::demo::members()); }
    let org = crate::repo().split('/').next().unwrap_or_default().to_string();
    let raw = crate::github::gh_api(&["api", "--paginate", &format!("orgs/{org}/teams/{slug}/members"), "--jq", ".[].login"])?;
    Ok(raw.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
}

/// The GitHub teams you're in, in the repo's org: (slug, name).
pub fn my_teams() -> Vec<(String, String)> {
    if crate::demo::on() { return vec![("platform".into(), "Platform team".into())]; }
    let org = crate::repo().split('/').next().unwrap_or_default().to_string();
    let jq = format!(".[] | select(.organization.login == \"{org}\") | [.slug, .name] | @tsv");
    crate::github::gh_api(&["api", "--paginate", "user/teams", "--jq", &jq])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\t').map(|(a, b)| (a.to_string(), b.to_string())))
        .collect()
}

/// Which PRs a group of the Everything view takes. Each PR goes to the first group that takes it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", content = "section", rename_all = "snake_case")]
pub enum Rule {
    /// Your own PRs.
    Mine,
    /// PRs by people in this section.
    Section(String),
    /// PRs anyone asked you to review.
    ReviewRequests,
    /// Whatever no group above took.
    Rest,
}

/// One group of the Everything view, in the order you set.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    pub rule: Rule,
    /// Still claims its PRs, so they don't fall to a later group, but doesn't show them.
    #[serde(default)]
    pub hidden: bool,
    /// Only PRs waiting on you.
    #[serde(default)]
    pub only_yours: bool,
    #[serde(default)]
    pub hide_drafts: bool,
}

impl Group {
    pub fn new(name: &str, rule: Rule) -> Group {
        Group { name: name.into(), rule, hidden: false, only_yours: false, hide_drafts: false }
    }
}

/// Your Everything groups. By default: your PRs, each section, other review requests, the rest.
/// A new section gets a group before the review requests; a deleted one loses its group.
pub fn groups(sections: &[Section]) -> Vec<Group> {
    let saved: Option<Vec<Group>> = crate::db::setting("everything").and_then(|j| serde_json::from_str(&j).ok());
    let mut g = saved.unwrap_or_else(|| vec![Group::new("My PRs", Rule::Mine), Group::new("Other review requests", Rule::ReviewRequests), Group::new("Everything else", Rule::Rest)]);
    g.retain(|x| match &x.rule {
        Rule::Section(id) => sections.iter().any(|s| &s.id == id),
        _ => true,
    });
    for s in sections {
        if !g.iter().any(|x| x.rule == Rule::Section(s.id.clone())) {
            let at = g.iter().position(|x| matches!(x.rule, Rule::ReviewRequests | Rule::Rest)).unwrap_or(g.len());
            g.insert(at, Group::new(&s.name, Rule::Section(s.id.clone())));
        }
    }
    g
}

pub fn save_groups(g: &[Group]) {
    crate::db::set_setting("everything", &serde_json::to_string(g).unwrap_or_default());
}
