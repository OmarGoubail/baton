//! Baton for iPhone. Phone screens over baton-core's types, with data from the Baton service
//! (`baton-serve`) on your tailnet. The phone holds one device token and nothing else.
//!
//! Screens: Pair, Inbox, PR, File, Review, Confirm. A review leaves the phone only when you
//! hold Send on Confirm; the service also refuses any write that doesn't say it was confirmed.
//!
//! For screenshots and development: BATON_URL and BATON_TOKEN override the saved pairing,
//! BATON_SCREEN opens a screen at launch ("pr:1211", "file:1176:0", "review:1211",
//! "confirm:1211", "pair"), and BATON_DRAFT fills the review text. No launch setting sends anything.

mod diff;
mod store;
mod ui;

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use baton_core::{Brief, Check, Comment, Item, Snapshot};
use rune::{App, AppSpec, Haptic, HapticOutcome, TextEdit, Tx, Waker};
use serde_json::{Value, json};

pub use diff::File;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Pair,
    Inbox,
    Pr(u32),
    File(u32, usize),
    Review(u32),
    Confirm(u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Approve,
    RequestChanges,
    Comment,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Verdict::Approve => "Approve",
            Verdict::RequestChanges => "Request changes",
            Verdict::Comment => "Comment",
        }
    }
    fn wire(self) -> &'static str {
        match self {
            Verdict::Approve => "approve",
            Verdict::RequestChanges => "request_changes",
            Verdict::Comment => "comment",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Step {
    Edit,
    Sending,
    Sent(String),
    Failed(String),
}

pub struct Draft {
    pub pr: u32,
    pub verdict: Verdict,
    pub edit: TextEdit,
    pub step: Step,
    /// The head commit you read, so the service refuses the review if new commits came in.
    pub head_sha: String,
}

pub struct Detail {
    pub item: Item,
    pub brief: Option<Brief>,
    pub files: Vec<File>,
    pub checks: Vec<Check>,
    pub comments: Vec<Comment>,
    pub conversation: Vec<Comment>,
}

/// The service's background work, as it last reported it.
#[derive(Default, Clone)]
pub struct Status {
    pub syncing: bool,
    pub error: Option<String>,
    pub briefing: Option<u32>,
}

pub struct Data {
    pub repo: String,
    pub snap: Snapshot,
    pub calls: HashMap<u32, (String, String)>,
    pub status: Status,
}

enum Msg {
    Snap(Result<Data, String>),
    Paired(Result<Data, String>),
    Detail(u32, Result<Detail, String>),
    Sent(u32, Result<String, String>),
}

pub struct State {
    pub base: String,
    token: String,
    pub data: Option<Data>,
    pub details: HashMap<u32, Detail>,
    pub detail_errors: HashMap<u32, String>,
    pub stack: Vec<Screen>,
    pub draft: Option<Draft>,
    pub error: Option<String>,
    pub loading: bool,
    pub pair_url: TextEdit,
    pub pair_token: TextEdit,
    pub pairing: bool,
    pub pair_error: Option<String>,
    start: Option<String>,
    tx: Option<Sender<Msg>>,
    rx: Option<Receiver<Msg>>,
    waker: Option<Waker>,
}

impl State {
    pub fn screen(&self) -> Screen {
        *self.stack.last().unwrap_or(&Screen::Inbox)
    }
    pub fn item(&self, n: u32) -> Option<&Item> {
        self.details.get(&n).map(|d| &d.item).or_else(|| self.data.as_ref()?.snap.get(n))
    }
    pub fn paired(&self) -> bool {
        !self.base.is_empty() && !self.token.is_empty()
    }
    pub fn push(&mut self, s: Screen) {
        if let Screen::Pr(n) | Screen::File(n, _) = s {
            self.load_detail(n, false);
        }
        self.stack.push(s);
    }
    pub fn back(&mut self) {
        if self.stack.len() > 1 {
            self.stack.pop();
        }
    }
    pub fn home(&mut self) {
        self.stack.truncate(1);
    }
    pub fn start_review(&mut self, n: u32, verdict: Verdict) {
        // A draft for another PR is dropped, never sent: text only leaves through Confirm.
        if self.draft.as_ref().is_none_or(|d| d.pr != n || d.step != Step::Edit) {
            let head_sha = self.item(n).map(|i| i.pr.head_sha.clone()).unwrap_or_default();
            self.draft = Some(Draft { pr: n, verdict, edit: TextEdit::default(), step: Step::Edit, head_sha });
        }
        if let Some(d) = &mut self.draft {
            d.verdict = verdict;
        }
        self.push(Screen::Review(n));
    }

    /// Runs `f` off the UI thread; each message it hands `out` wakes the UI as it arrives.
    fn spawn(&self, f: impl FnOnce(&dyn Fn(Msg)) + Send + 'static) {
        let (Some(tx), Some(w)) = (self.tx.clone(), self.waker.clone()) else { return };
        std::thread::spawn(move || {
            f(&|m| {
                let _ = tx.send(m);
                w();
            })
        });
    }

    /// Reads the snapshot; with `sync`, asks the service to sync first and follows it until done.
    pub fn refresh(&mut self, sync: bool) {
        if !self.paired() || (self.loading && !sync) {
            return;
        }
        self.loading = true;
        let (base, token) = (self.base.clone(), self.token.clone());
        self.spawn(move |out| {
            if sync && let Err(e) = post(&base, &token, "/v1/sync", &json!({})) {
                out(Msg::Snap(Err(e)));
                return;
            }
            // Follow the service's sync for up to two minutes, showing each step.
            for round in 0..60 {
                let r = snapshot(&base, &token);
                let busy = r.as_ref().is_ok_and(|d| d.status.syncing);
                out(Msg::Snap(r));
                if !sync || !busy || round == 59 {
                    break;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    }

    pub fn load_detail(&mut self, n: u32, again: bool) {
        if !again && (self.details.contains_key(&n) || self.detail_errors.contains_key(&n)) {
            return;
        }
        self.detail_errors.remove(&n);
        let (base, token) = (self.base.clone(), self.token.clone());
        self.spawn(move |out| {
            let r = get(&base, &token, &format!("/v1/pr/{n}")).and_then(|v| {
                fn list<T: serde::de::DeserializeOwned>(v: &serde_json::Value, k: &str) -> Vec<T> {
                    serde_json::from_value(v[k].clone()).unwrap_or_default()
                }
                Ok(Detail {
                    item: serde_json::from_value(v["item"].clone()).map_err(|e| e.to_string())?,
                    brief: serde_json::from_value(v["brief"].clone()).ok(),
                    files: diff::parse(v["diff"].as_str().unwrap_or_default()),
                    checks: list(&v, "checks"),
                    comments: list(&v, "comments"),
                    conversation: list(&v, "conversation"),
                })
            });
            out(Msg::Detail(n, r));
        });
    }

    /// Pairs with the URL and token typed in (or a pasted `baton://pair` link), after one test read.
    pub fn pair(&mut self) {
        let (mut url, mut token) = (self.pair_url.text.trim().to_string(), self.pair_token.text.trim().to_string());
        if let Some((u, t)) = store::parse_pair(&url) {
            (url, token) = (u, t);
        }
        let url = url.trim_end_matches('/').to_string();
        if !url.starts_with("https://") && !url.starts_with("http://") {
            self.pair_error = Some("The address starts with https://".into());
            return;
        }
        if token.is_empty() {
            self.pair_error = Some("Paste the device token from baton-serve device add".into());
            return;
        }
        self.pairing = true;
        self.pair_error = None;
        self.spawn(move |out| {
            let r = snapshot(&url, &token).and_then(|d| store::save(&url, &token).map(|_| d));
            out(Msg::Paired(r));
        });
    }

    pub fn unpair(&mut self) {
        store::forget();
        self.base.clear();
        self.token.clear();
        self.data = None;
        self.details.clear();
        self.stack = vec![Screen::Pair];
    }

    /// The only path out of the phone: holding Send on the Confirm screen.
    pub fn send(&mut self) {
        let Some(d) = &mut self.draft else { return };
        if d.step != Step::Edit {
            return;
        }
        d.step = Step::Sending;
        let n = d.pr;
        let body = json!({ "verdict": d.verdict.wire(), "body": d.edit.text.trim(), "head_sha": d.head_sha, "confirmed": true });
        let (base, token) = (self.base.clone(), self.token.clone());
        self.spawn(move |out| {
            let r = post(&base, &token, &format!("/v1/pr/{n}/review"), &body).map(|v| v["message"].as_str().unwrap_or("Sent").to_string());
            out(Msg::Sent(n, r));
        });
    }

    /// BATON_SCREEN, once the data it needs is here.
    fn open_start(&mut self) {
        let Some(start) = self.start.take() else { return };
        let parts: Vec<&str> = start.split(':').collect();
        let n: u32 = parts.get(1).and_then(|p| p.parse().ok()).unwrap_or(0);
        if parts[0] == "pair" || n == 0 {
            return;
        }
        self.push(Screen::Pr(n));
        match parts[0] {
            "file" => self.push(Screen::File(n, parts.get(2).and_then(|p| p.parse().ok()).unwrap_or(0))),
            "review" | "confirm" => {
                self.start_review(n, if parts.get(2) == Some(&"changes") { Verdict::RequestChanges } else { Verdict::Approve });
                if let Some(d) = &mut self.draft {
                    d.edit = TextEdit::new(std::env::var("BATON_DRAFT").unwrap_or_default());
                }
                if parts[0] != "review" {
                    self.push(Screen::Confirm(n));
                }
            }
            _ => {}
        }
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(30))).http_status_as_error(false).build().into()
}

fn answer(r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value, String> {
    let mut resp = r.map_err(|e| format!("Can't reach Baton: {e}"))?;
    let ok = resp.status().is_success();
    let v: Value = resp.body_mut().read_json().unwrap_or_default();
    if ok {
        Ok(v)
    } else {
        Err(v["error"].as_str().map(String::from).unwrap_or_else(|| format!("Baton answered {}", resp.status())))
    }
}

fn get(base: &str, token: &str, path: &str) -> Result<Value, String> {
    answer(agent().get(&format!("{base}{path}")).header("Authorization", &format!("Bearer {token}")).call())
}

fn post(base: &str, token: &str, path: &str, body: &Value) -> Result<Value, String> {
    answer(agent().post(&format!("{base}{path}")).header("Authorization", &format!("Bearer {token}")).send_json(body))
}

fn snapshot(base: &str, token: &str) -> Result<Data, String> {
    let v = get(base, token, "/v1/snapshot")?;
    let snap: Snapshot = serde_json::from_value(v["snapshot"].clone()).map_err(|e| format!("snapshot: {e}"))?;
    let calls = v["briefs"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, b)| Some((k.parse().ok()?, (b["call"].as_str()?.to_string(), b["why"].as_str().unwrap_or_default().to_string()))))
        .collect();
    let st = &v["status"];
    let status = Status { syncing: st["syncing"] == true, error: st["error"].as_str().map(String::from), briefing: st["briefing"].as_u64().map(|n| n as u32) };
    Ok(Data { repo: v["repo"].as_str().unwrap_or_default().to_string(), snap, calls, status })
}

fn init() -> State {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let base = env("BATON_URL").or_else(store::url).unwrap_or_default();
    let token = env("BATON_TOKEN").or_else(store::token).unwrap_or_default();
    let start = env("BATON_SCREEN");
    let paired = !base.is_empty() && !token.is_empty();
    State {
        pair_url: TextEdit::new(base.clone()),
        pair_token: TextEdit::default(),
        base,
        token,
        data: None,
        details: HashMap::new(),
        detail_errors: HashMap::new(),
        stack: vec![if paired && start.as_deref() != Some("pair") { Screen::Inbox } else { Screen::Pair }],
        draft: None,
        error: None,
        loading: false,
        pairing: false,
        pair_error: None,
        start,
        tx: None,
        rx: None,
        waker: None,
    }
}

fn setup(s: &mut State, waker: Waker) {
    let (tx, rx) = channel();
    s.tx = Some(tx);
    s.rx = Some(rx);
    s.waker = Some(waker);
    s.refresh(false);
}

fn poll(s: &mut State, _: f64, tx: &mut Tx) -> bool {
    let msgs: Vec<Msg> = s.rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
    let any = !msgs.is_empty();
    for m in msgs {
        match m {
            Msg::Snap(r) => {
                match r {
                    Ok(d) => {
                        s.loading = d.status.syncing && s.loading;
                        s.data = Some(d);
                        s.error = None;
                        s.open_start();
                    }
                    Err(e) => {
                        s.loading = false;
                        s.error = Some(e);
                    }
                }
                if s.data.as_ref().is_none_or(|d| !d.status.syncing) {
                    s.loading = false;
                }
            }
            Msg::Paired(r) => {
                s.pairing = false;
                match r {
                    Ok(d) => {
                        s.base = store::url().unwrap_or_default();
                        s.token = store::token().unwrap_or_default();
                        s.data = Some(d);
                        s.error = None;
                        s.pair_token = TextEdit::default();
                        s.stack = vec![Screen::Inbox];
                        tx.haptic(Haptic::Notify(HapticOutcome::Success));
                    }
                    Err(e) => s.pair_error = Some(e),
                }
            }
            Msg::Detail(n, Ok(d)) => {
                s.details.insert(n, d);
            }
            Msg::Detail(n, Err(e)) => {
                s.detail_errors.insert(n, e);
            }
            Msg::Sent(n, r) => {
                if let Some(d) = s.draft.as_mut().filter(|d| d.pr == n) {
                    let ok = r.is_ok();
                    d.step = match r {
                        Ok(m) => Step::Sent(m),
                        Err(e) => Step::Failed(e),
                    };
                    tx.haptic(Haptic::Notify(if ok { HapticOutcome::Success } else { HapticOutcome::Error }));
                    if ok {
                        s.details.remove(&n);
                    }
                }
            }
        }
    }
    any
}

/// `baton://pair?...` pairs this device; `baton://pr/<n>` opens a PR.
fn on_open_url(s: &mut State, url: &str, _: &mut Tx) {
    if let Some((u, t)) = store::parse_pair(url) {
        s.pair_url = TextEdit::new(u);
        s.pair_token = TextEdit::new(t);
        s.stack = vec![Screen::Pair];
        s.pair();
    } else if let Some(n) = url.strip_prefix("baton://pr/").and_then(|n| n.trim_matches('/').parse().ok())
        && s.paired()
    {
        s.home();
        s.push(Screen::Pr(n));
    }
}

/// Coming back to the app reads the snapshot again, and the open PR.
fn on_visibility(s: &mut State, visible: bool, _: &mut Tx) {
    if visible && s.paired() {
        s.refresh(false);
        if let Screen::Pr(n) = s.screen() {
            s.load_detail(n, true);
        }
    }
}

pub fn app() -> App<State> {
    let spec = AppSpec::<State> { setup: Some(setup), poll: Some(poll), ..AppSpec::new("Baton", (393.0, 852.0), init, ui::view) };
    App::new(spec).on_open_url(on_open_url).on_visibility(on_visibility)
}

pub fn start() {
    app().run();
}

/// The entry point the Xcode app's `main` calls. It never returns.
#[unsafe(no_mangle)]
pub extern "C" fn baton_phone_main() {
    start();
}
