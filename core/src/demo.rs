//! Demo mode (`BATON_DEMO=1`): made-up PRs, diffs, briefs, comments and agent threads from
//! `demo/demo.json`, which `scripts/demo-data.py` builds. Nothing in it is real, and nothing is
//! sent anywhere: GitHub, Amp and Slack calls return their demo answers instead. The data goes
//! through the same logic as a real sync, so stacks, workstreams and who has the ball are worked
//! out as they would be. Each run starts from a fresh database in the temp folder.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use crate::github::Fetched;
use crate::threads::{CatchUp, Link};
use crate::{Brief, Check, Comment, Pr, Snapshot, ThreadRef};

const RAW: &str = include_str!("../demo/demo.json");

/// What a send returns in the demo.
pub const NOT_SENT: &str = "Demo: nothing was sent";

/// The demo's answer to any ⌘L question.
pub const ANSWER: &str = "This is the demo, so no agent reads the code. In a real repo, Amp or Claude Code answers here, \
and cites the lines it read so you can click them.";

pub fn on() -> bool {
    std::env::var("BATON_DEMO").is_ok_and(|v| !v.is_empty() && v != "0")
}

pub fn home() -> PathBuf {
    std::env::temp_dir().join("baton-demo")
}

/// The demo data, with its times ("-90", minutes before now) turned into dates.
fn data() -> &'static Value {
    static DATA: OnceLock<Value> = OnceLock::new();
    DATA.get_or_init(|| {
        let mut v: Value = serde_json::from_str(RAW).expect("demo.json");
        dates(&mut v, crate::db::now());
        v
    })
}

fn dates(v: &mut Value, now: u64) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                let minutes = x.as_str().filter(|_| matches!(k.as_str(), "updated_at" | "created_at" | "at" | "updated")).and_then(|s| s.parse::<i64>().ok());
                match minutes {
                    Some(m) => *x = Value::String(rfc3339(now.saturating_add_signed(m * 60))),
                    None => dates(x, now),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| dates(x, now)),
        _ => {}
    }
}

/// `secs` since 1970 as `2026-12-17T14:03:11Z`.
fn rfc3339(secs: u64) -> String {
    let (days, rem) = ((secs / 86_400) as i64, secs % 86_400);
    // Howard Hinnant's days-to-civil.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem / 60 % 60, rem % 60)
}

fn get<T: serde::de::DeserializeOwned + Default>(v: &Value) -> T {
    serde_json::from_value(v.clone()).unwrap_or_default()
}

fn thread(ws: &Value) -> ThreadRef {
    let id = ws["id"].as_str().unwrap_or_default().to_string();
    ThreadRef { url: format!("https://ampcode.com/threads/{id}"), id, title: ws["title"].as_str().unwrap_or_default().into(), state: ws["state"].as_str().map(String::from) }
}

/// The demo's PRs, through the same decisions a real sync makes.
pub fn snapshot() -> Snapshot {
    let d = data();
    let (mut mine, mut requested, mut team, mut links) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for x in d["prs"].as_array().into_iter().flatten() {
        let pr: Pr = get(&x["pr"]);
        match x["kind"].as_str() {
            Some("requested") => requested.push(pr),
            Some("team") => team.push(pr),
            _ => {
                let ws = x["ws"].as_str().map(|k| thread(&d["workstreams"][k]));
                links.push(Link { thread: ws.clone(), workstream: ws.clone(), by: ws.map(|_| crate::threads::LABEL.to_string()) });
                mine.push(pr);
            }
        }
    }
    let viewer = d["viewer"].as_str().unwrap_or_default().to_string();
    let members = members();
    let gh = Fetched { viewer: viewer.clone(), members: members.clone(), mine, requested, team };
    let mut items = crate::ball::decide(&gh, links);
    items.sort_by_key(|i| i.pr.number);
    Snapshot { viewer, synced_at: crate::db::now(), took_ms: 0, items, members }
}

pub fn members() -> Vec<String> {
    get(&data()["members"])
}

pub fn checks(n: u32) -> Vec<Check> {
    get(&data()["checks"][n.to_string()])
}

/// The PR's review comments ("comments") or its conversation ("conversation").
pub fn comments(which: &str, n: u32) -> Vec<Comment> {
    get(&data()[which][n.to_string()])
}

pub fn catch_up(id: &str) -> Option<CatchUp> {
    serde_json::from_value(data()["catch_ups"].get(id)?.clone()).ok()
}

/// Fills the demo database once per run: settings, the snapshot, diffs and briefs.
pub fn seed_once() {
    static SEEDED: AtomicBool = AtomicBool::new(false);
    if SEEDED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::fs::remove_dir_all(home());
    let d = data();
    crate::db::set_setting("repo", d["repo"].as_str().unwrap_or_default());
    crate::db::set_setting("slack_channel", "team-platform");
    crate::db::set_setting("sections", &d["sections"].to_string());
    let snap = snapshot();
    for i in &snap.items {
        if let Some(patch) = d["patches"][i.pr.number.to_string()].as_str() {
            crate::db::put_diff(&i.pr, patch);
        }
        if let Some(b) = d["briefs"].get(i.pr.number.to_string()) {
            let _ = crate::db::put_brief(i.pr.number, &get::<Brief>(b));
        }
    }
    let _ = crate::db::set_kv("snapshot", &serde_json::to_string(&snap).unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_match_known_days() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        // 2024 is a leap year: Feb 29 exists, and Mar 1 follows it.
        assert_eq!(rfc3339(1_709_164_800), "2024-02-29T00:00:00Z");
        assert_eq!(rfc3339(1_709_251_199), "2024-02-29T23:59:59Z");
        assert_eq!(rfc3339(1_798_000_000), "2026-12-23T04:26:40Z");
    }

    #[test]
    fn demo_stacks_and_balls_come_out_as_designed() {
        let s = snapshot();
        let item = |n| s.get(n).unwrap();
        // Billing is a stack of four, bottom first.
        assert_eq!(item(1201).stack.as_ref().map(|st| (st.pos, st.len)), Some((1, 4)));
        assert_eq!(item(1204).stack.as_ref().map(|st| (st.pos, st.len, st.bottom)), Some((4, 4, 1201)));
        // The conflicting bottom of onboarding waits on you; failing CI asks for the thread.
        assert_eq!(item(1176).ball, crate::Ball::You);
        assert_eq!(item(1215).action, Some(crate::Action::SendFailures));
        assert!(s.items.iter().all(|i| data()["patches"][i.pr.number.to_string()].is_string()));
    }
}
