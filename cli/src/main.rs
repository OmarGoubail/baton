//! `baton`: what's waiting on you, for you and your agents.
//!
//!   baton sync               fetch everything and write the snapshot
//!   baton next [--json]      your move, in order
//!   baton pr <n> [--json]    one PR: who has the ball, its thread, the drafted next action
//!   baton pod [--json]       your pod's open PRs
//!   baton brief <n>          the AI brief for a PR, written on first ask
//!   baton claim <n>...       link PRs to this agent's thread for good (labels it pr-<n>)
//!   baton thread <id>        catch up on a thread: its status, your last message, the agent's since
//!   baton all --json         the whole snapshot
//!   baton set <key> [value]  show or change a setting: repo, checkout, slack_channel, review_rules

use baton_core::{Ball, Item, Kind, Snapshot};

fn line(i: &Item) -> String {
    let stack = i.stack.as_ref().map(|s| format!(" [{}/{}]", s.pos, s.len)).unwrap_or_default();
    let ws = i.workstream.as_ref().map(|w| format!("  · {}", w.title)).unwrap_or_default();
    format!("#{}{stack}  {:<9} {}  — {}{ws}", i.pr.number, i.ball.label(), i.pr.title, i.why)
}

fn snapshot() -> Snapshot {
    baton_core::load().unwrap_or_else(|| {
        eprintln!("no snapshot yet; syncing");
        sync()
    })
}

fn sync() -> Snapshot {
    match baton_core::sync(&mut |m| eprintln!("{m}")) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("sync failed: {e}");
            std::process::exit(1)
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let json = args.iter().any(|a| a == "--json");
    let print = |v: serde_json::Value| println!("{}", serde_json::to_string_pretty(&v).unwrap());
    match args.first().map(String::as_str) {
        Some("set") => {
            let Some(key) = args.get(1) else {
                eprintln!("usage: baton set <repo|checkout|slack_channel|review_rules> [value]");
                std::process::exit(2)
            };
            match args.get(2..).filter(|v| !v.is_empty()) {
                Some(v) => baton_core::db::set_setting(key, &v.join(" ")),
                None => println!("{}", baton_core::db::setting(key).unwrap_or_default()),
            }
        }
        Some("sync") => {
            let s = sync();
            eprintln!("{} items, {} your move, {} ms", s.items.len(), s.your_move().len(), s.took_ms);
        }
        Some("next") | None => {
            let s = snapshot();
            let q = s.your_move();
            if json {
                print(serde_json::json!(q.iter().map(|i| serde_json::json!({
                    "pr": i.pr.number, "title": i.pr.title, "url": i.pr.url, "ball": i.ball, "why": i.why,
                    "action": i.action, "thread": i.thread, "workstream": i.workstream.as_ref().map(|w| &w.title),
                })).collect::<Vec<_>>()));
            } else {
                for i in q {
                    println!("{}", line(i));
                }
            }
        }
        Some("pr") => {
            let s = snapshot();
            let Some(n) = args.get(1).and_then(|n| n.trim_start_matches('#').parse::<u32>().ok()) else {
                eprintln!("usage: baton pr <number>");
                std::process::exit(2)
            };
            // A PR Baton doesn't track is fetched from GitHub on the spot.
            let fetched;
            let i = match s.get(n) {
                Some(i) => i,
                None => match baton_core::fetch_pr(n) {
                    Ok(i) => {
                        fetched = i;
                        &fetched
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        std::process::exit(1)
                    }
                },
            };
            if json {
                let mut v = serde_json::to_value(i).unwrap();
                v["draft"] = baton_core::draft(i).into();
                v["checks"] = serde_json::to_value(baton_core::detail::checks(&i.pr).unwrap_or_default()).unwrap();
                v["comments"] = serde_json::to_value(baton_core::detail::comments(&i.pr).unwrap_or_default()).unwrap();
                v["brief"] = serde_json::to_value(baton_core::load_brief(&i.pr)).unwrap();
                print(v);
            } else {
                println!("{}\n{}", line(i), i.pr.url);
                if let Some(t) = &i.thread {
                    println!("thread: {} ({}, {})", t.title, t.url, i.linked_by.as_deref().unwrap_or(""));
                }
                if let Some(a) = i.action {
                    println!("next: {}\n\n{}", a.label(), baton_core::draft(i));
                }
            }
        }
        Some("pod") => {
            let s = snapshot();
            let pod: Vec<&Item> = s.items.iter().filter(|i| i.kind == Kind::Team || (i.kind == Kind::ReviewRequest && s.members.contains(&i.pr.author))).collect();
            if json {
                print(serde_json::to_value(&pod).unwrap());
            } else {
                for i in pod {
                    println!("{:<12} {}", i.pr.author, line(i));
                }
            }
        }
        Some("brief") => {
            let s = snapshot();
            let Some(i) = args.get(1).and_then(|n| n.trim_start_matches('#').parse().ok()).and_then(|n| s.get(n)) else {
                eprintln!("usage: baton brief <number>");
                std::process::exit(2)
            };
            let b = baton_core::load_brief(&i.pr).map(Ok).unwrap_or_else(|| baton_core::write_brief(&i.pr));
            match b {
                Ok(b) => print(serde_json::to_value(b).unwrap()),
                Err(e) => {
                    eprintln!("brief failed: {e}");
                    std::process::exit(1)
                }
            }
        }
        Some("claim") => {
            // Agents run this right after opening PRs; Amp sets the thread's ID in its shell.
            let thread = std::env::var("AMP_CURRENT_THREAD_ID").ok().or_else(|| args.iter().position(|a| a == "--thread").and_then(|i| args.get(i + 1).cloned()));
            let nums: Vec<u32> = args[1..].iter().filter_map(|a| a.trim_start_matches('#').parse().ok()).collect();
            let (Some(t), false) = (thread, nums.is_empty()) else {
                eprintln!("usage: baton claim <number>... [--thread T-...] (inside an Amp thread, the thread is found on its own)");
                std::process::exit(2)
            };
            match baton_core::threads::claim(&t, &nums) {
                Ok(()) => println!("{t} owns {}", nums.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(" ")),
                Err(e) => {
                    eprintln!("claim failed: {e}");
                    std::process::exit(1)
                }
            }
        }
        Some("thread") => {
            let Some(c) = args.get(1).and_then(|id| baton_core::threads::catch_up(id)) else {
                eprintln!("usage: baton thread <thread id> (reads it with `amp threads export`)");
                std::process::exit(2)
            };
            print(serde_json::to_value(c).unwrap())
        }
        Some("all") => print(serde_json::to_value(snapshot()).unwrap()),
        Some(other) => {
            eprintln!("unknown command {other}; try sync, next, pr <n>, pod, claim <n>, thread <id>, all, set <key> [value]");
            std::process::exit(2)
        }
    }
    let _ = Ball::You;
}
