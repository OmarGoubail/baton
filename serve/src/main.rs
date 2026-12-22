//! baton-serve: Baton's data and actions over HTTP, for the iPhone app and other clients.
//!
//! It runs on one machine that is always on and calls baton-core as the Mac app does, so
//! GitHub, Amp and model credentials stay on that machine. Clients hold only a device token.
//! Serve it on your tailnet only (`tailscale serve`), never with Funnel or a public port.
//!
//!   baton-serve                       run the service (BATON_LISTEN, default 127.0.0.1:8448)
//!   baton-serve device add <name>     make a device token and print it with a pairing link
//!   baton-serve device list           list devices
//!   baton-serve device remove <name>  revoke a device
//!   baton-serve briefer               run brief agents for the service (see briefer.rs)
//!   baton-serve brief <n>             write PR n's brief now, through the briefer
//!
//! Environment: BATON_HOME (data), BATON_URL (this service's tailnet URL, for pairing links),
//! BATON_ALLOW_LOGINS (optional: comma-separated Tailscale logins that `tailscale serve` must
//! report, in addition to the token), BATON_BRIEFER_URL (the briefer; without it there are
//! no briefs), BATON_BRIEFS=0 (no briefs), BATON_DEMO=1 (demo data).
//!
//! API (JSON; every route but /v1/health needs `Authorization: Bearer <device token>`):
//!   GET  /v1/health              { ok, version }
//!   GET  /v1/snapshot            { repo, viewer, status, snapshot, briefs: { "<n>": { call, why } } }
//!   POST /v1/sync                asks for a sync now; 202
//!   GET  /v1/pr/<n>              { item, brief, diff, checks, comments, conversation }
//!   POST /v1/pr/<n>/review       { verdict: approve|request_changes|comment, body, head_sha,
//!                                  confirmed: true }. Refused unless confirmed, without
//!                                  head_sha, when GitHub can't be read, and with 409 when
//!                                  the PR's head moved since the client read it.

mod briefer;
mod devices;
mod worker;

use std::io::Read;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use baton_core::act::{self, Verdict};
use baton_core::{Item, Snapshot};
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response, Server};

struct Ctx {
    status: Arc<Mutex<worker::Status>>,
    wake: Mutex<Sender<()>>,
    allow: Vec<String>,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] | ["serve"] => serve(),
        ["briefer"] => briefer::run(),
        ["brief", n] => {
            let url = std::env::var("BATON_BRIEFER_URL").unwrap_or_default();
            let Ok(n) = n.trim_start_matches('#').parse() else { fail("usage: baton-serve brief <number>") };
            if url.is_empty() {
                fail("Set BATON_BRIEFER_URL: briefs run only in the briefer");
            }
            match find(n).map_err(|(_, v)| v["error"].as_str().unwrap_or("not found").to_string()).and_then(|i| briefer::write(&url, &i.pr)) {
                Ok(b) => println!("{}", serde_json::to_string_pretty(&b).unwrap_or_default()),
                Err(e) => fail(&e),
            }
        }
        ["device", "add", name] => match devices::add(name) {
            Ok(token) => {
                let url = std::env::var("BATON_URL").unwrap_or_default();
                println!("Device: {name}\nToken:  {token}");
                if url.is_empty() {
                    println!("Set BATON_URL to this service's tailnet URL to get a pairing link.");
                } else {
                    println!("Pair:   baton://pair?url={}&token={token}", encode(&url));
                    println!("Open the link on the device, or show it as a QR code: qrencode -t ansiutf8 '<link>'");
                }
            }
            Err(e) => fail(&e),
        },
        ["device", "list"] => {
            for (name, _, created) in devices::load() {
                println!("{name}\tadded {created}");
            }
        }
        ["device", "remove", name] => match devices::remove(name) {
            Ok(true) => println!("Removed {name}. Its token no longer works."),
            Ok(false) => println!("No device named {name}"),
            Err(e) => fail(&e),
        },
        _ => {
            eprintln!("usage: baton-serve [device add|list|remove <name>]");
            std::process::exit(2)
        }
    }
}

fn fail(e: &str) -> ! {
    eprintln!("{e}");
    std::process::exit(1)
}

fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn serve() {
    if let Ok(repo) = std::env::var("BATON_GITHUB_REPO").map(|r| r.trim().to_string())
        && !repo.is_empty()
    {
        baton_core::db::set_setting("repo", &repo);
    }
    if devices::load().is_empty() && !baton_core::demo::on() {
        eprintln!("No devices yet. Add one with: baton-serve device add <name>");
    }
    let addr = std::env::var("BATON_LISTEN").unwrap_or_else(|_| "127.0.0.1:8448".into());
    let server = Server::http(&addr).unwrap_or_else(|e| fail(&format!("listen on {addr}: {e}")));
    eprintln!("baton-serve {} on http://{addr} (repo {}, demo {})", env!("CARGO_PKG_VERSION"), baton_core::repo(), baton_core::demo::on());

    let status = Arc::new(Mutex::new(worker::Status::default()));
    let (wake, rx) = std::sync::mpsc::channel();
    let st = status.clone();
    std::thread::spawn(move || worker::run(st, rx));
    let allow = std::env::var("BATON_ALLOW_LOGINS").unwrap_or_default().split(',').map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty()).collect();
    let ctx = Arc::new(Ctx { status, wake: Mutex::new(wake), allow });

    for req in server.incoming_requests() {
        let ctx = ctx.clone();
        std::thread::spawn(move || handle(req, &ctx));
    }
}

fn header<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name)).map(|h| h.value.as_str())
}

fn handle(mut req: Request, ctx: &Ctx) {
    let method = req.method().clone();
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("").trim_matches('/').to_string();
    let seg: Vec<&str> = path.split('/').collect();
    let device = header(&req, "Authorization").and_then(devices::check);
    // `tailscale serve` adds the caller's login; with an allowlist, a token alone isn't enough.
    let login = header(&req, "Tailscale-User-Login").unwrap_or("").to_lowercase();
    let allowed = ctx.allow.is_empty() || ctx.allow.contains(&login);
    let mut body = Vec::new();
    let _ = req.as_reader().take(1 << 20).read_to_end(&mut body);

    let (code, out) = match (&method, seg.as_slice()) {
        (Method::Get, ["v1", "health"]) => (200, json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") })),
        _ if device.is_none() => (401, json!({ "error": "Unknown device token. Pair this device again." })),
        _ if !allowed => (403, json!({ "error": "This tailnet login may not use Baton" })),
        (Method::Get, ["v1", "snapshot"]) => snapshot(ctx),
        (Method::Post, ["v1", "sync"]) => {
            let _ = ctx.wake.lock().unwrap().send(());
            (202, json!({ "status": ctx.status.lock().unwrap().json() }))
        }
        (Method::Get, ["v1", "pr", n]) => match n.parse() {
            Ok(n) => pr(n),
            Err(_) => (400, json!({ "error": "Bad PR number" })),
        },
        (Method::Post, ["v1", "pr", n, "review"]) => match n.parse() {
            Ok(n) => review(ctx, n, &body, device.as_deref().unwrap_or("")),
            Err(_) => (400, json!({ "error": "Bad PR number" })),
        },
        _ => (404, json!({ "error": "No such route" })),
    };
    eprintln!("{method} /{path} {code} {}", device.as_deref().unwrap_or("-"));
    let resp = Response::from_string(out.to_string())
        .with_status_code(code)
        .with_header(Header::from_bytes("Content-Type", "application/json").unwrap())
        .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap());
    let _ = req.respond(resp);
}

fn loaded() -> Result<Snapshot, (u16, Value)> {
    baton_core::load().ok_or((503, json!({ "error": "The first sync is still running. Try again in a minute." })))
}

fn snapshot(ctx: &Ctx) -> (u16, Value) {
    let snap = match loaded() {
        Ok(s) => s,
        Err(e) => return e,
    };
    let briefs: serde_json::Map<String, Value> = snap
        .items
        .iter()
        .filter_map(|i| baton_core::db::brief(&i.pr).map(|b| (i.pr.number.to_string(), json!({ "call": b.call, "why": b.why }))))
        .collect();
    (200, json!({ "repo": baton_core::repo(), "viewer": snap.viewer, "status": ctx.status.lock().unwrap().json(), "briefs": briefs, "snapshot": snap }))
}

/// A tracked PR from the snapshot, or one fetched from GitHub by number.
fn find(n: u32) -> Result<Item, (u16, Value)> {
    match loaded()?.get(n) {
        Some(i) => Ok(i.clone()),
        None => baton_core::fetch_pr(n).map_err(|e| (404, json!({ "error": e }))),
    }
}

fn pr(n: u32) -> (u16, Value) {
    let item = match find(n) {
        Ok(i) => i,
        Err(e) => return e,
    };
    let p = &item.pr;
    let (checks, comments, conversation) = std::thread::scope(|sc| {
        let a = sc.spawn(|| baton_core::detail::checks(p).unwrap_or_default());
        let b = sc.spawn(|| baton_core::detail::comments(p).unwrap_or_default());
        let c = sc.spawn(|| baton_core::detail::conversation(p).unwrap_or_default());
        (a.join().unwrap_or_default(), b.join().unwrap_or_default(), c.join().unwrap_or_default())
    });
    let brief = baton_core::db::brief(p);
    let diff = baton_core::diff(p);
    (200, json!({ "item": item, "brief": brief, "diff": diff, "checks": checks, "comments": comments, "conversation": conversation }))
}

/// The only write in phase 1. It runs only when the client says the person confirmed it.
fn review(ctx: &Ctx, n: u32, body: &[u8], device: &str) -> (u16, Value) {
    let req: Value = serde_json::from_slice(body).unwrap_or_default();
    if req["confirmed"] != true {
        return (400, json!({ "error": "Not confirmed, so nothing was sent" }));
    }
    let verdict = match req["verdict"].as_str() {
        Some("approve") => Verdict::Approve,
        Some("request_changes") => Verdict::RequestChanges,
        Some("comment") => Verdict::Comment,
        _ => return (400, json!({ "error": "Unknown verdict" })),
    };
    let text = req["body"].as_str().unwrap_or_default();
    if verdict != Verdict::Approve && text.trim().is_empty() {
        return (400, json!({ "error": "This review needs a comment" }));
    }
    let snap = match loaded() {
        Ok(s) => s,
        Err(e) => return e,
    };
    let item = match find(n) {
        Ok(i) => i,
        Err(e) => return e,
    };
    if item.pr.author == snap.viewer {
        return (400, json!({ "error": "You can't review your own PR" }));
    }
    // The review is for the commit the person read, checked against what GitHub has now. When
    // GitHub can't be read, nothing is sent.
    let Some(seen) = req["head_sha"].as_str().filter(|s| !s.is_empty()) else {
        return (400, json!({ "error": "Missing head_sha: which commit did you read?" }));
    };
    let now = match baton_core::refresh(&item.pr) {
        Ok(p) => p,
        Err(e) => return (502, json!({ "error": format!("Couldn't read #{n} from GitHub, so nothing was sent: {e}") })),
    };
    if !now.is_open() {
        return (409, json!({ "error": format!("#{n} is {} now, so nothing was sent", now.ended().unwrap_or("closed").to_lowercase()) }));
    }
    if seen != now.head_sha {
        return (409, json!({ "error": format!("#{n} has new commits since you read it, so nothing was sent. Read it again.") }));
    }
    let result = act::review(&item, verdict, text);
    audit(device, n, req["verdict"].as_str().unwrap_or(""), &result);
    let _ = ctx.wake.lock().unwrap().send(());
    match result {
        Ok(m) => (200, json!({ "message": m })),
        Err(e) => (502, json!({ "error": e })),
    }
}

/// One line per write in `<home>/writes.log`: when, which device, what, and how it ended.
fn audit(device: &str, n: u32, what: &str, result: &Result<String, String>) {
    use std::io::Write;
    let line = format!("{} {device} #{n} review {what} {}\n", baton_core::db::now(), match result {
        Ok(m) => format!("ok: {m}"),
        Err(e) => format!("failed: {e}"),
    });
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(baton_core::home().join("writes.log")) {
        let _ = f.write_all(line.as_bytes());
    }
}
