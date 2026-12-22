//! The service's own background work: a sync every five minutes (or when a client asks), then
//! briefs for the PRs that lack one, one at a time, oldest head first.

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

/// What clients see about the background work.
#[derive(Default)]
pub struct Status {
    pub syncing: bool,
    pub synced_at: u64,
    pub error: Option<String>,
    pub briefing: Option<u32>,
}

impl Status {
    pub fn json(&self) -> Value {
        json!({ "syncing": self.syncing, "synced_at": self.synced_at, "error": self.error, "briefing": self.briefing })
    }
}

const EVERY: Duration = Duration::from_secs(300);

pub fn run(status: Arc<Mutex<Status>>, wake: Receiver<()>) {
    // A brief that failed is not tried again for the same head commit, which saves model cost.
    let mut failed: HashSet<(u32, String)> = HashSet::new();
    loop {
        status.lock().unwrap().syncing = true;
        let result = baton_core::sync(&mut |m| eprintln!("sync: {m}"));
        {
            let mut st = status.lock().unwrap();
            st.syncing = false;
            match &result {
                Ok(s) => {
                    st.synced_at = s.synced_at;
                    st.error = None;
                }
                Err(e) => {
                    eprintln!("sync failed: {e}");
                    st.error = Some(e.clone());
                }
            }
        }
        // Briefs read PR text anyone can write, so they are written only in the briefer, which
        // holds no GitHub token, Amp sign-in or device tokens. Without one, there are no briefs.
        let briefer = std::env::var("BATON_BRIEFER_URL").ok().filter(|u| !u.is_empty());
        let briefs_on = briefer.is_some() && std::env::var("BATON_BRIEFS").map_or(true, |v| v != "0");
        let mut asked = false;
        if let (Ok(snap), true) = (&result, briefs_on) {
            let wanted: Vec<baton_core::Pr> = snap
                .items
                .iter()
                .filter(|i| !i.pr.draft && baton_core::db::brief(&i.pr).is_none() && !failed.contains(&(i.pr.number, i.pr.head_sha.clone())))
                .map(|i| i.pr.clone())
                .collect();
            for pr in wanted {
                // A client asked for a sync: do it now and come back to briefs after.
                if wake.try_recv().is_ok() {
                    asked = true;
                    break;
                }
                status.lock().unwrap().briefing = Some(pr.number);
                if let Err(e) = crate::briefer::write(briefer.as_deref().unwrap_or_default(), &pr) {
                    eprintln!("brief #{} failed: {e}", pr.number);
                    failed.insert((pr.number, pr.head_sha.clone()));
                }
                status.lock().unwrap().briefing = None;
            }
        }
        if !asked {
            match wake.recv_timeout(EVERY) {
                Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        // Several asks while busy make one sync.
        while wake.try_recv().is_ok() {}
    }
}
