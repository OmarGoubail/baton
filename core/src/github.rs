//! GitHub through the `gh` CLI: one search query per list, run in parallel, and `gh pr diff`.

use std::process::Command;

use serde_json::Value;

use crate::{Pr, REPO, par_map};

const QUERY: &str = include_str!("sync.graphql");

pub struct Fetched {
    pub viewer: String,
    pub members: Vec<String>,
    pub mine: Vec<Pr>,
    pub requested: Vec<Pr>,
    pub team: Vec<Pr>,
}

fn gh(args: &[&str]) -> Result<String, String> {
    let out = Command::new("gh").args(args).output().map_err(|e| format!("gh: {e}"))?;
    if !out.status.success() {
        return Err(format!("gh {}: {}", args.first().unwrap_or(&""), String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Searches open PRs. `threads` asks for each PR's review threads, which make up most of a
/// query's GraphQL cost; only your own PRs use them ("comments wait on you").
fn search(q: &str, n: u32, threads: bool) -> Result<(String, Vec<Pr>), String> {
    let light: String = QUERY.lines().filter(|l| !l.contains("reviewThreads")).collect::<Vec<_>>().join("\n");
    let query = format!("query={}", if threads { QUERY } else { &light });
    let qq = format!("q={q}");
    let nn = format!("n={n}");
    // GitHub's GraphQL search sometimes answers 502 under load; one retry covers it.
    let raw = gh(&["api", "graphql", "-f", &query, "-f", &qq, "-F", &nn]).or_else(|_| gh(&["api", "graphql", "-f", &query, "-f", &qq, "-F", &nn]))?;
    let v: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    if let Some(e) = v.get("errors") {
        return Err(format!("graphql: {e}"));
    }
    let viewer = v["data"]["viewer"]["login"].as_str().unwrap_or_default().to_string();
    let prs = v["data"]["search"]["nodes"].as_array().cloned().unwrap_or_default().iter().filter(|n| n["number"].is_u64())
        // Search lags a merge or close by minutes, but each PR's own state is current.
        .filter(|n| n["state"].as_str().is_none_or(|st| st == "OPEN"))
        .map(pr)
        .collect();
    Ok((viewer, prs))
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn pr(n: &Value) -> Pr {
    let author = s(&n["author"]["login"]);
    let reviews = n["latestReviews"]["nodes"].as_array().cloned().unwrap_or_default();
    let by = |state: &str| reviews.iter().filter(|r| r["state"] == state).map(|r| s(&r["author"]["login"])).collect();
    let waiting = n["reviewThreads"]["nodes"]
        .as_array()
        .map(|ts| {
            ts.iter()
                .filter(|t| t["isResolved"] == false)
                .filter(|t| t["comments"]["nodes"][0]["author"]["login"].as_str().is_some_and(|a| a != author && !a.ends_with("[bot]") && a != "coderabbitai"))
                .count() as u32
        })
        .unwrap_or(0);
    Pr {
        number: n["number"].as_u64().unwrap_or(0) as u32,
        title: s(&n["title"]),
        url: s(&n["url"]),
        body: s(&n["body"]),
        author,
        draft: n["isDraft"].as_bool().unwrap_or(false),
        head: s(&n["headRefName"]),
        base: s(&n["baseRefName"]),
        head_sha: s(&n["headRefOid"]),
        additions: n["additions"].as_u64().unwrap_or(0) as u32,
        deletions: n["deletions"].as_u64().unwrap_or(0) as u32,
        files: n["changedFiles"].as_u64().unwrap_or(0) as u32,
        review_decision: s(&n["reviewDecision"]),
        mergeable: s(&n["mergeable"]),
        checks: s(&n["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"]),
        requested: n["reviewRequests"]["nodes"]
            .as_array()
            .map(|rs| rs.iter().filter_map(|r| r["requestedReviewer"]["login"].as_str().or(r["requestedReviewer"]["slug"].as_str())).map(String::from).collect())
            .unwrap_or_default(),
        approved_by: by("APPROVED"),
        changes_by: by("CHANGES_REQUESTED"),
        waiting_threads: waiting,
        updated_at: s(&n["updatedAt"]),
        labels: n["labels"]["nodes"].as_array().map(|ls| ls.iter().map(|l| crate::Label { name: s(&l["name"]), color: s(&l["color"]) }).collect()).unwrap_or_default(),
        reviews: reviews.iter().map(|r| (s(&r["author"]["login"]), s(&r["state"]))).collect(),
        state: s(&n["state"]).into(),
        auto_merge: !n["autoMergeRequest"].is_null(),
    }
}

/// One PR by number, open or not, for a PR Baton doesn't track yet.
/// Asks GitHub's REST API, whose quota is separate from GraphQL's, which the sync spends.
pub fn one(number: u32) -> Result<Pr, String> {
    // The PR and its reviews are two calls; they run side by side.
    let (pull, reviews) = std::thread::scope(|sc| {
        let r = sc.spawn(|| gh(&["api", &format!("repos/{REPO}/pulls/{number}/reviews?per_page=100")]));
        (gh(&["api", &format!("repos/{REPO}/pulls/{number}")]), r.join().unwrap_or_else(|_| Err("gh: crashed".into())))
    });
    let v: Value = serde_json::from_str(&pull?).map_err(|e| e.to_string())?;
    // Each reviewer's latest verdict; comments alone don't change it.
    let reviews: Vec<Value> = serde_json::from_str(&reviews?).unwrap_or_default();
    let mut latest: Vec<(String, String)> = Vec::new();
    for r in &reviews {
        let (who, state) = (s(&r["user"]["login"]), s(&r["state"]));
        match latest.iter_mut().find(|l| l.0 == who) {
            Some(l) if state != "COMMENTED" => l.1 = state,
            Some(_) => {}
            None => latest.push((who, state)),
        }
    }
    let by = |st: &str| latest.iter().filter(|l| l.1 == st).map(|l| l.0.clone()).collect::<Vec<_>>();
    let (approved_by, changes_by) = (by("APPROVED"), by("CHANGES_REQUESTED"));
    let review_decision = if !changes_by.is_empty() { "CHANGES_REQUESTED" } else if !approved_by.is_empty() { "APPROVED" } else { "REVIEW_REQUIRED" };
    Ok(Pr {
        number,
        title: s(&v["title"]),
        url: s(&v["html_url"]),
        body: s(&v["body"]),
        author: s(&v["user"]["login"]),
        draft: v["draft"].as_bool().unwrap_or(false),
        head: s(&v["head"]["ref"]),
        base: s(&v["base"]["ref"]),
        head_sha: s(&v["head"]["sha"]),
        additions: v["additions"].as_u64().unwrap_or(0) as u32,
        deletions: v["deletions"].as_u64().unwrap_or(0) as u32,
        files: v["changed_files"].as_u64().unwrap_or(0) as u32,
        review_decision: review_decision.into(),
        mergeable: match v["mergeable"].as_bool() { Some(true) => "MERGEABLE", Some(false) => "CONFLICTING", None => "UNKNOWN" }.into(),
        requested: v["requested_reviewers"].as_array().into_iter().flatten().map(|r| s(&r["login"])).collect(),
        approved_by,
        changes_by,
        updated_at: s(&v["updated_at"]),
        labels: v["labels"].as_array().into_iter().flatten().map(|l| crate::Label { name: s(&l["name"]), color: s(&l["color"]) }).collect(),
        reviews: latest,
        state: if v["merged"].as_bool().unwrap_or(false) { crate::PrState::Merged } else if v["state"] == "closed" { crate::PrState::Closed } else { crate::PrState::Open },
        auto_merge: !v["auto_merge"].is_null(),
        ..Default::default()
    })
}

pub(crate) fn gh_api(args: &[&str]) -> Result<String, String> {
    gh(args)
}

pub fn fetch() -> Result<Fetched, String> {
    let viewer = gh(&["api", "user", "--jq", ".login"])?.trim().to_string();
    let members = crate::sections::everyone(&crate::sections::load(), &viewer);
    // GitHub caps a search query's length, so section members go six authors to a query.
    let mut queries = vec![
        (format!("repo:{REPO} is:pr is:open author:@me"), 80, true),
        (format!("repo:{REPO} is:pr is:open review-requested:@me"), 50, false),
    ];
    for chunk in members.chunks(6) {
        let authors: String = chunk.iter().map(|m| format!(" author:{m}")).collect();
        queries.push((format!("repo:{REPO} is:pr is:open{authors}"), 100, false));
    }
    let mut res = par_map(&queries, 4, |(q, n, t)| search(q, *n, *t)).into_iter();
    let (_, mine) = res.next().unwrap()?;
    let (_, requested) = res.next().unwrap()?;
    let mut team = Vec::new();
    for r in res {
        team.extend(r?.1);
    }
    Ok(Fetched { viewer, members, mine, requested, team })
}

/// Stores the diff of every PR whose head commit has none yet: from the local mirror after one
/// `git fetch`, else from `gh pr diff`. Returns how many it stored.
pub fn prefetch_diffs(prs: &[&Pr]) -> usize {
    let fetched = crate::mirror::fetch(prs);
    let missing: Vec<&&Pr> = prs.iter().filter(|p| !p.head_sha.is_empty() && !crate::db::has_diff(p)).collect();
    par_map(&missing, 8, |p| {
        let patch = fetched.as_ref().ok().and_then(|_| crate::mirror::diff(p).ok()).or_else(|| gh(&["pr", "diff", &p.number.to_string(), "-R", &REPO.to_string()]).ok());
        patch.is_some_and(|d| crate::db::put_diff(p, &d)) as usize
    })
    .into_iter()
    .sum()
}
