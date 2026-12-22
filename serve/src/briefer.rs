//! `baton-serve briefer`: runs brief agents away from the service's credentials.
//!
//! A brief agent reads PR text that anyone can write, so it runs in its own container: another
//! user, only the Amp key in its environment, the mirror mounted read-only, no data volume (so
//! no device tokens) and no GitHub token anywhere. The service sends it the prompt and saves
//! the JSON it gets back; the agent itself can reach nothing the service holds.
//!
//!   POST /v1/brief { mirror: "<owner>__<name>.git", prompt, title, model } -> { text }

use std::io::Read;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Value, json};
use tiny_http::{Header, Method, Response, Server};

/// One agent at a time: the host has two cores and other apps.
static ONE: Mutex<()> = Mutex::new(());

pub fn run() {
    for key in ["GH_TOKEN", "GITHUB_TOKEN", "BATON_GITHUB_REPO"] {
        if std::env::var_os(key).is_some() {
            eprintln!("briefer: refusing to start with {key} set. Give it only the Amp key.");
            std::process::exit(2);
        }
    }
    if baton_core::home().join("devices.json").exists() {
        eprintln!("briefer: refusing to start where it can read devices.json");
        std::process::exit(2);
    }
    let root = PathBuf::from(std::env::var("BATON_MIRRORS").unwrap_or_else(|_| "/mirror".into()));
    let addr = std::env::var("BATON_LISTEN").unwrap_or_else(|_| "0.0.0.0:8081".into());
    let server = Server::http(&addr).unwrap_or_else(|e| {
        eprintln!("listen on {addr}: {e}");
        std::process::exit(1)
    });
    eprintln!("briefer on http://{addr}, mirrors in {}", root.display());
    for mut req in server.incoming_requests() {
        let root = root.clone();
        std::thread::spawn(move || {
            let mut body = Vec::new();
            let _ = req.as_reader().take(1 << 20).read_to_end(&mut body);
            let (code, out) = match (req.method(), req.url()) {
                (Method::Get, "/v1/health") => (200, json!({ "ok": true })),
                (Method::Post, "/v1/brief") => brief(&root, &body),
                _ => (404, json!({ "error": "No such route" })),
            };
            eprintln!("{} {} {code}", req.method(), req.url());
            let resp = Response::from_string(out.to_string()).with_status_code(code).with_header(Header::from_bytes("Content-Type", "application/json").unwrap());
            let _ = req.respond(resp);
        });
    }
}

fn brief(root: &std::path::Path, body: &[u8]) -> (u16, Value) {
    let req: Value = serde_json::from_slice(body).unwrap_or_default();
    let mirror = req["mirror"].as_str().unwrap_or_default();
    // A plain directory name, so a request can't point the agent anywhere but a mirror.
    if mirror.is_empty() || !mirror.ends_with(".git") || !mirror.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) || mirror.starts_with('.') {
        return (400, json!({ "error": "Bad mirror name" }));
    }
    let dir = root.join(mirror);
    if !dir.join("HEAD").exists() {
        return (404, json!({ "error": format!("No mirror {mirror}") }));
    }
    let (Some(prompt), Some(title)) = (req["prompt"].as_str(), req["title"].as_str()) else {
        return (400, json!({ "error": "Need prompt and title" }));
    };
    let model = req["model"].as_str().filter(|m| !m.is_empty());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    match baton_core::amp::ask(prompt, title, model, &dir, Duration::from_secs(15 * 60)) {
        Ok(text) => (200, json!({ "text": text })),
        Err(e) => (502, json!({ "error": e })),
    }
}

/// The service's side: asks the briefer for a PR's brief and saves it.
pub fn write(url: &str, pr: &baton_core::Pr) -> Result<baton_core::Brief, String> {
    let (provider, model) = baton_core::brief_model();
    if provider != "amp" {
        return Err(format!("briefs use amp in the service, not {provider}"));
    }
    let prompt = baton_core::brief_prompt(pr)?;
    let mirror = baton_core::mirror::path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(16 * 60))).http_status_as_error(false).build().into();
    let body = json!({ "mirror": mirror, "prompt": prompt, "title": format!("Baton brief #{}", pr.number), "model": model });
    let mut resp = agent.post(&format!("{}/v1/brief", url.trim_end_matches('/'))).send_json(&body).map_err(|e| format!("briefer: {e}"))?;
    let ok = resp.status().is_success();
    let v: Value = resp.body_mut().read_json().unwrap_or_default();
    if !ok {
        return Err(format!("briefer: {}", v["error"].as_str().unwrap_or("failed")));
    }
    baton_core::save_brief(pr, v["text"].as_str().unwrap_or_default())
}
