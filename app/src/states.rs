//! The app's state machines: what each PR's send is doing, where the background sync is, and
//! what the PR page offers. Each is one value, so the app can't show two states at once, such as
//! a send button beside "Sending…" or Approve after you approved. `docs/states.md` draws them.

use std::collections::HashMap;

use baton_core::act::Verdict;
use baton_core::{Item, Kind, Pr};

use crate::{Draft, DraftKind};

/// One PR's send: in flight, or how the last one ended.
pub enum SendState {
    Sending { kind: DraftKind, doing: String },
    Done(Result<String, String>),
}

/// Every PR's send. A PR has one send at a time: a second waits until the first lands.
#[derive(Default)]
pub struct Sends(HashMap<u32, SendState>);

impl Sends {
    /// Starts a send, unless one for this PR is still in flight.
    pub fn start(&mut self, pr: u32, kind: DraftKind, doing: String) -> Result<(), String> {
        if let Some(d) = self.doing(pr) {
            return Err(format!("Wait: {d}"));
        }
        self.0.insert(pr, SendState::Sending { kind, doing });
        Ok(())
    }

    /// The send landed. Returns what it was, or None when no send was in flight for this PR.
    pub fn finish(&mut self, pr: u32, result: Result<String, String>) -> Option<DraftKind> {
        let Some(SendState::Sending { kind, .. }) = self.0.get(&pr) else { return None };
        let kind = *kind;
        self.0.insert(pr, SendState::Done(result));
        Some(kind)
    }

    /// What is in flight for this PR, such as "Merging…".
    pub fn doing(&self, pr: u32) -> Option<&str> {
        match self.0.get(&pr) {
            Some(SendState::Sending { doing, .. }) => Some(doing),
            _ => None,
        }
    }

    pub fn get(&self, pr: u32) -> Option<&SendState> {
        self.0.get(&pr)
    }
}

/// The background sync. Only one runs at a time.
#[derive(Clone, PartialEq, Debug)]
pub enum SyncState {
    Idle,
    /// `stale`: something changed on GitHub (you sent a review, a merge) after this sync read
    /// it, so its result is old before it lands.
    Running { stale: bool },
    /// The last sync failed with this message. The next one tries again.
    Failed(String),
}

impl SyncState {
    /// Asks for a sync. Returns true when one should start now; while one runs, marks it stale
    /// instead, so another starts when it lands.
    pub fn request(&mut self) -> bool {
        match self {
            SyncState::Running { stale } => {
                *stale = true;
                false
            }
            _ => {
                *self = SyncState::Running { stale: false };
                true
            }
        }
    }

    /// A sync ended with `error`, or none. Returns true when its result is current and should
    /// replace the snapshot; false when it is stale, and the caller asks for another.
    pub fn land(&mut self, error: Option<&str>) -> bool {
        let stale = matches!(self, SyncState::Running { stale: true });
        *self = match error {
            _ if stale => SyncState::Idle,
            Some(e) => SyncState::Failed(e.to_string()),
            None => SyncState::Idle,
        };
        !stale
    }

    pub fn running(&self) -> bool {
        matches!(self, SyncState::Running { .. })
    }
}

/// Whether the PR is yours: GitHub lets no one approve or request changes on their own PR.
fn yours(i: &Item, viewer: &str) -> bool {
    i.kind == Kind::Mine || (!viewer.is_empty() && i.pr.author.eq_ignore_ascii_case(viewer))
}

/// Your standing verdict on someone else's PR.
pub fn standing(pr: &Pr, viewer: &str) -> Option<Verdict> {
    match pr.verdict_of(viewer)? {
        "APPROVED" => Some(Verdict::Approve),
        "CHANGES_REQUESTED" => Some(Verdict::RequestChanges),
        _ => None,
    }
}

/// Whether `kind` makes sense for this PR now, or why not. The review bar, the keys and ⌘Enter
/// all ask this, so a key can't open what the bar hides and a stale draft can't go out.
pub fn allowed(i: &Item, viewer: &str, kind: DraftKind) -> Result<(), String> {
    let n = i.pr.number;
    let verdict = matches!(kind, DraftKind::Approve | DraftKind::RequestChanges | DraftKind::Review);
    let merge = matches!(kind, DraftKind::Squash | DraftKind::Rebase | DraftKind::AutoSquash);
    if let Some(end) = i.pr.ended().filter(|_| verdict || merge || kind == DraftKind::Close) {
        return Err(format!("#{n} is {}", end.to_lowercase()));
    }
    match kind {
        DraftKind::Approve | DraftKind::RequestChanges if yours(i, viewer) => Err("You can't approve or request changes on your own PR".into()),
        DraftKind::Approve if standing(&i.pr, viewer) == Some(Verdict::Approve) => Err(format!("You already approved #{n}")),
        DraftKind::RequestChanges if standing(&i.pr, viewer) == Some(Verdict::RequestChanges) => Err(format!("You already requested changes on #{n}")),
        _ if merge && i.pr.draft => Err(format!("#{n} is a draft")),
        DraftKind::AutoSquash if i.pr.auto_merge => Err(format!("#{n} already merges when CI passes")),
        DraftKind::Close if !yours(i, viewer) => Err("Only the PR's author closes it from Baton".into()),
        _ => Ok(()),
    }
}

/// Approved, green and without conflicts: GitHub merges it now.
pub fn ready(pr: &Pr) -> bool {
    pr.review_decision == "APPROVED" && pr.checks == "SUCCESS" && pr.mergeable != "CONFLICTING"
}

/// What the merge button does.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Merge {
    /// Merge (squash) now.
    Now,
    /// Ask GitHub to merge once CI and reviews pass.
    WhenGreen,
    /// Auto-merge is on already: GitHub merges it when it can.
    Queued,
    /// A draft can't merge.
    No,
}

/// The way M and the merge button merge this PR.
pub fn merge(pr: &Pr) -> Merge {
    match () {
        _ if !pr.is_open() || pr.draft => Merge::No,
        _ if ready(pr) => Merge::Now,
        _ if pr.auto_merge => Merge::Queued,
        _ => Merge::WhenGreen,
    }
}

/// What the review bar over the diff shows: one value, worked out from the PR's state, your
/// verdict, the open draft and the send in flight.
#[derive(Debug, PartialEq)]
pub enum Bar {
    /// Merged or Closed: nothing is left to review or merge.
    Ended(&'static str),
    /// A send for this PR is in flight: no button can start another.
    Sending(String),
    /// A review draft is open: the verdicts it can switch between, and the one picked.
    Review { choices: Vec<DraftKind>, pick: usize },
    /// A merge or close draft is open.
    Drafting,
    /// A draft with its own buttons is open in the diff or the description: a comment, a reply,
    /// a resolve, an edit or the description.
    Inline,
    Buttons {
        /// Approve and Request changes show (someone else's PR), with your standing verdict
        /// in place of its button.
        verdicts: bool,
        standing: Option<Verdict>,
        merge: Merge,
        close: bool,
    },
}

pub fn bar(i: &Item, viewer: &str, draft: Option<&Draft>, doing: Option<&str>) -> Bar {
    if let Some(end) = i.pr.ended() {
        return Bar::Ended(end);
    }
    if let Some(d) = doing {
        return Bar::Sending(d.to_string());
    }
    let draft = draft.filter(|d| d.pr == i.pr.number);
    match draft.map(|d| d.kind) {
        Some(kind @ (DraftKind::Review | DraftKind::Approve | DraftKind::RequestChanges)) => {
            // A verdict you can't give drops out, but the draft's own stays, so the bar never
            // shows a kind other than the one ⌘Enter would send.
            let choices: Vec<DraftKind> = [DraftKind::Review, DraftKind::Approve, DraftKind::RequestChanges].into_iter().filter(|k| *k == kind || allowed(i, viewer, *k).is_ok()).collect();
            let pick = choices.iter().position(|k| *k == kind).unwrap_or(0);
            Bar::Review { choices, pick }
        }
        Some(DraftKind::Squash | DraftKind::Rebase | DraftKind::AutoSquash | DraftKind::Close) => Bar::Drafting,
        Some(DraftKind::Comment | DraftKind::Reply | DraftKind::Resolve(_) | DraftKind::Edit(_) | DraftKind::Note | DraftKind::Body) => Bar::Inline,
        _ => Bar::Buttons { verdicts: !yours(i, viewer), standing: standing(&i.pr, viewer), merge: merge(&i.pr), close: yours(i, viewer) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use baton_core::{Ball, PrState};

    fn item(kind: Kind) -> Item {
        let pr = Pr { number: 7, author: if kind == Kind::Mine { "me".into() } else { "sam".into() }, ..Default::default() };
        Item { pr, kind, ball: Ball::You, why: String::new(), action: None, stack: None, thread: None, workstream: None, linked_by: None }
    }

    fn draft(kind: DraftKind) -> Draft {
        Draft { pr: 7, kind, edit: rune::TextEdit::new(String::new()), at: None, target: 0 }
    }

    #[test]
    fn approve_goes_once_you_approved() {
        let mut i = item(Kind::ReviewRequest);
        assert!(allowed(&i, "me", DraftKind::Approve).is_ok());
        baton_core::reviewed(&mut i, "me", "APPROVED");
        assert!(allowed(&i, "me", DraftKind::Approve).is_err(), "the A key opens Approve again");
        assert!(allowed(&i, "me", DraftKind::RequestChanges).is_ok());
        assert_eq!(bar(&i, "me", None, None), Bar::Buttons { verdicts: true, standing: Some(Verdict::Approve), merge: Merge::WhenGreen, close: false });
        // A review draft can't switch to Approve either.
        assert_eq!(bar(&i, "me", Some(&draft(DraftKind::Review)), None), Bar::Review { choices: vec![DraftKind::Review, DraftKind::RequestChanges], pick: 0 });
    }

    #[test]
    fn no_verdict_on_your_own_pr() {
        let i = item(Kind::Mine);
        assert!(allowed(&i, "me", DraftKind::Approve).is_err());
        assert!(allowed(&i, "me", DraftKind::Close).is_ok());
        // An Approve draft opened anyway shows as Approve, not as Comment, and ⌘Enter refuses it.
        assert_eq!(bar(&i, "me", Some(&draft(DraftKind::Approve)), None), Bar::Review { choices: vec![DraftKind::Review, DraftKind::Approve], pick: 1 });
    }

    #[test]
    fn nothing_merges_twice() {
        let mut i = item(Kind::Mine);
        i.pr.end(PrState::Merged);
        assert_eq!(bar(&i, "me", Some(&draft(DraftKind::Squash)), None), Bar::Ended("Merged"));
        for k in [DraftKind::Squash, DraftKind::AutoSquash, DraftKind::Close, DraftKind::Review] {
            assert!(allowed(&i, "me", k).is_err());
        }
        // Auto-merge on: the button says so, and a second request is refused.
        let mut i = item(Kind::Mine);
        i.pr.auto_merge = true;
        assert_eq!(merge(&i.pr), Merge::Queued);
        assert!(allowed(&i, "me", DraftKind::AutoSquash).is_err());
        i.pr.draft = true;
        assert!(allowed(&i, "me", DraftKind::Squash).is_err());
    }

    #[test]
    fn one_send_per_pr() {
        let mut s = Sends::default();
        s.start(7, DraftKind::Approve, "Approving…".into()).unwrap();
        assert!(s.start(7, DraftKind::Squash, "Merging…".into()).is_err());
        assert!(s.start(8, DraftKind::Squash, "Merging…".into()).is_ok());
        assert_eq!(bar(&item(Kind::Team), "me", None, s.doing(7)), Bar::Sending("Approving…".into()));
        assert!(s.finish(7, Ok("Approved #7".into())) == Some(DraftKind::Approve));
        assert!(s.doing(7).is_none() && matches!(s.get(7), Some(SendState::Done(Ok(_)))));
        // A late or repeated answer changes nothing.
        assert!(s.finish(7, Err("late".into())).is_none());
        assert!(matches!(s.get(7), Some(SendState::Done(Ok(_)))));
        assert!(s.start(7, DraftKind::Squash, "Merging…".into()).is_ok());
    }

    #[test]
    fn a_sync_that_read_github_before_a_send_is_dropped() {
        let mut s = SyncState::Idle;
        assert!(s.request());
        // You approve while it runs: its snapshot still has you unapproved.
        assert!(!s.request());
        assert!(!s.land(None), "a stale sync overwrote the approval");
        assert_eq!(s, SyncState::Idle);
        assert!(s.request());
        assert!(s.land(Some("rate limited")));
        assert_eq!(s, SyncState::Failed("rate limited".into()));
        assert!(s.request() && s.running());
    }
}
