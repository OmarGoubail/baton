//! Who has the ball, and the one next action for each PR.

use std::collections::HashMap;

use crate::github::Fetched;
use crate::threads::Link;
use crate::{Action, Ball, Item, Kind, Pr, Stack};

fn failing(p: &Pr) -> bool {
    matches!(p.checks.as_str(), "FAILURE" | "ERROR")
}

fn pending(p: &Pr) -> bool {
    matches!(p.checks.as_str(), "PENDING" | "EXPECTED")
}

/// Stacks among your PRs: a PR whose base is another open PR's head sits on it.
fn stacks(mine: &[Pr]) -> HashMap<u32, Stack> {
    let by_head: HashMap<&str, &Pr> = mine.iter().map(|p| (p.head.as_str(), p)).collect();
    let mut out = HashMap::new();
    for p in mine {
        // Walk down to the bottom.
        let mut chain = vec![p];
        while let Some(below) = by_head.get(chain.last().unwrap().base.as_str()) {
            if chain.iter().any(|c| c.number == below.number) {
                break;
            }
            chain.push(below);
        }
        let pos = chain.len();
        let bottom = chain.last().unwrap();
        // The tallest branch above this PR: a stack can split, and each branch counts its own length.
        let above = height(p, mine, 0);
        if pos + above > 1 {
            out.insert(p.number, Stack { pos, len: pos + above, bottom: bottom.number });
        }
    }
    out
}

/// How many PRs the tallest branch above `p` holds.
fn height(p: &Pr, mine: &[Pr], depth: usize) -> usize {
    if depth > 50 {
        return 0;
    }
    mine.iter().filter(|q| q.base == p.head && q.number != p.number).map(|q| 1 + height(q, mine, depth + 1)).max().unwrap_or(0)
}

fn mine_item(p: &Pr, stack: Option<Stack>, link: Link, below: Option<&Pr>) -> Item {
    let above = stack.as_ref().map_or(0, |s| s.len - s.pos);
    let blocks = if above > 0 { format!(", holding up {above} above it") } else { String::new() };
    let running = link.thread.as_ref().is_some_and(|t| t.running());
    let (ball, why, action) = if p.draft {
        (Ball::Draft, "Draft".to_string(), None)
    } else if let (Some(s), Some(b)) = (&stack, below) {
        let _ = b;
        (Ball::Below, format!("Waits on {}/{} (#{})", s.pos - 1, s.len, b.number), None)
    } else if p.mergeable == "CONFLICTING" {
        (Ball::You, format!("Conflicts with {}{blocks}", p.base), Some(Action::AskRebase))
    } else if failing(p) {
        let what = if p.review_decision == "APPROVED" { "Approved, but checks fail" } else { "Checks fail" };
        (Ball::You, format!("{what}{blocks}"), Some(Action::SendFailures))
    } else if !p.changes_by.is_empty() {
        (Ball::You, format!("{} requested changes", p.changes_by.join(", ")), Some(Action::SendComments))
    } else if p.waiting_threads > 0 {
        let n = p.waiting_threads;
        (Ball::You, format!("{n} review comment{} wait on you", if n == 1 { "" } else { "s" }), Some(Action::SendComments))
    } else if running {
        (Ball::Agent, "Agent thread is working".to_string(), None)
    } else if pending(p) {
        (Ball::Ci, "Checks running".to_string(), None)
    } else if p.review_decision == "APPROVED" {
        (Ball::Ready, "Approved and green".to_string(), Some(Action::Merge))
    } else if p.requested.is_empty() {
        (Ball::Reviewer, "Green, no human reviewer yet".to_string(), Some(Action::AskSlackReview))
    } else {
        (Ball::Reviewer, format!("Waiting on {}", p.requested.join(", ")), None)
    };
    Item { pr: p.clone(), kind: Kind::Mine, ball, why, action, stack, thread: link.thread, workstream: link.workstream, linked_by: link.by }
}

/// `login` just reviewed someone else's PR with `state` (APPROVED or CHANGES_REQUESTED). Moves
/// the item where the next sync will put it: your verdict counts, you're no longer asked, and the
/// ball and reason follow.
pub fn reviewed(item: &mut Item, login: &str, state: &str) {
    item.pr.set_verdict(login, state);
    item.pr.requested.retain(|r| !r.eq_ignore_ascii_case(login));
    if item.kind == Kind::Mine {
        return;
    }
    if item.kind == Kind::ReviewRequest {
        item.kind = Kind::Team;
    }
    let fresh = other_item(&item.pr, item.kind);
    (item.ball, item.why, item.action) = (fresh.ball, fresh.why, fresh.action);
}

pub(crate) fn other_item(p: &Pr, kind: Kind) -> Item {
    let (ball, why, action) = match kind {
        Kind::ReviewRequest => (Ball::You, format!("{} asked for your review", p.author), Some(Action::StartReview)),
        _ if p.draft => (Ball::Draft, "Draft".to_string(), None),
        _ if p.review_decision == "APPROVED" => (Ball::Ready, "Approved".to_string(), None),
        _ => (Ball::Reviewer, "Needs review".to_string(), None),
    };
    Item { pr: p.clone(), kind, ball, why, action, stack: None, thread: None, workstream: None, linked_by: None }
}

/// A stack is one piece of work, so all its PRs share a workstream: the one most of them were
/// linked to, preferring one nearer the bottom on a tie. Thread search links each PR on its
/// own and can land PRs of one stack in different threads, or in a review thread; review
/// threads only count when nothing else was found. PRs not linked yet join their stack's.
fn one_workstream_per_stack(items: &mut [Item]) {
    let mut stacks: HashMap<u32, Vec<usize>> = HashMap::new();
    for (n, i) in items.iter().enumerate() {
        if let Some(st) = &i.stack {
            stacks.entry(st.bottom).or_default().push(n);
        }
    }
    for members in stacks.values() {
        // A PR its thread claimed is certain, so only claimed PRs vote when there are any.
        let claimed: Vec<usize> = members.iter().copied().filter(|&n| items[n].linked_by.as_deref() == Some(crate::threads::LABEL)).collect();
        let voters = if claimed.is_empty() { members } else { &claimed };
        let review = |t: &crate::ThreadRef| t.title.to_lowercase().contains("review");
        // workstream id → (votes, lowest position, workstream)
        let mut votes: HashMap<String, (usize, usize, crate::ThreadRef)> = HashMap::new();
        let any_plain = voters.iter().any(|&n| items[n].workstream.as_ref().is_some_and(|w| !review(w)));
        for &n in voters {
            let Some(w) = items[n].workstream.as_ref().filter(|w| !any_plain || !review(w)) else { continue };
            let pos = items[n].stack.as_ref().map_or(0, |s| s.pos);
            let v = votes.entry(w.id.clone()).or_insert((0, usize::MAX, w.clone()));
            v.0 += 1;
            v.1 = v.1.min(pos);
        }
        let Some((_, _, ws)) = votes.into_values().max_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1))) else { continue };
        for &n in members {
            items[n].workstream = Some(ws.clone());
        }
    }
}

pub fn decide(gh: &Fetched, links: Vec<Link>) -> Vec<Item> {
    let stacks = stacks(&gh.mine);
    let mut items: Vec<Item> = gh
        .mine
        .iter()
        .zip(links)
        .map(|(p, link)| {
            let stack = stacks.get(&p.number).cloned();
            let below = gh.mine.iter().find(|q| q.head == p.base);
            mine_item(p, stack, link, below)
        })
        .collect();
    one_workstream_per_stack(&mut items);
    let mut seen: Vec<u32> = items.iter().map(|i| i.pr.number).collect();
    for p in &gh.requested {
        if !seen.contains(&p.number) {
            seen.push(p.number);
            items.push(other_item(p, Kind::ReviewRequest));
        }
    }
    for p in &gh.team {
        if !seen.contains(&p.number) {
            seen.push(p.number);
            items.push(other_item(p, Kind::Team));
        }
    }
    items
}

/// The message Baton drafts for an item's action. Nothing is sent until you press ⌘Enter.
pub fn draft(i: &Item) -> String {
    let p = &i.pr;
    match i.action {
        Some(Action::SendFailures) => format!(
            "Checks fail on #{} ({}). Read the failing jobs with `gh pr checks {}`, fix them on branch {}, and push.",
            p.number, p.url, p.number, p.head
        ),
        Some(Action::AskRebase) => format!(
            "#{} ({}) conflicts with {}. Rebase {} onto origin/{}, resolve the conflicts, run the affected tests, and push with --force-with-lease.",
            p.number, p.url, p.base, p.head, p.base
        ),
        Some(Action::SendComments) => format!(
            "#{} ({}) has unresolved review comments that wait on us. Read them with `gh pr view {} --comments`, address each one, reply on it, and push.",
            p.number, p.url, p.number
        ),
        Some(Action::AskSlackReview) => format!(
            "Could someone review #{}? {}\n{} (+{} −{}, {} files). CI is green.",
            p.number, p.url, p.title, p.additions, p.deletions, p.files
        ),
        Some(Action::StartReview) => format!("Review #{} by {}: {}", p.number, p.author, p.url),
        Some(Action::Merge) => format!("Merge #{} into {}.", p.number, p.base),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ThreadRef;

    fn item(n: u32, bottom: u32, pos: usize, ws: Option<&str>) -> Item {
        let pr = Pr { number: n, ..Default::default() };
        let workstream = ws.map(|t| ThreadRef { id: t.to_string(), title: t.to_string(), url: String::new(), state: None });
        Item { pr, kind: Kind::Mine, ball: Ball::Below, why: String::new(), action: None, stack: Some(Stack { pos, len: 5, bottom }), thread: None, workstream, linked_by: None }
    }

    fn ws(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| i.workstream.as_ref().map_or("-", |w| w.title.as_str())).collect()
    }

    #[test]
    fn a_stack_lands_in_one_workstream() {
        // As io linked them: the bottom and top to one thread, the middle three to another.
        let mut usage = vec![item(1, 1, 1, Some("Perf")), item(2, 1, 2, Some("Usage")), item(3, 1, 3, Some("Usage")), item(4, 1, 4, Some("Usage")), item(5, 1, 5, Some("Perf"))];
        one_workstream_per_stack(&mut usage);
        assert_eq!(ws(&usage), ["Usage"; 5]);

        // Review threads lose to any real one, a tie goes to the thread nearer the bottom, and
        // unlinked PRs join the stack's.
        let mut history = vec![item(10, 10, 1, Some("Change log")), item(11, 10, 2, Some("Perf")), item(12, 10, 3, Some("Sol review: 4/9")), item(13, 10, 4, Some("Sol review: 5/9")), item(14, 10, 5, None)];
        one_workstream_per_stack(&mut history);
        assert_eq!(ws(&history), ["Change log"; 5]);

        // A claimed PR decides for the whole stack, even outvoted by guesses.
        let mut cx = vec![item(20, 20, 1, Some("Perf")), item(21, 20, 2, Some("Perf")), item(22, 20, 3, Some("CX"))];
        cx[2].linked_by = Some(crate::threads::LABEL.into());
        one_workstream_per_stack(&mut cx);
        assert_eq!(ws(&cx), ["CX"; 3]);
    }

    #[test]
    fn your_verdict_replaces_your_last_one() {
        // Someone else's approval stands; yours flips from changes to approved and you're no
        // longer asked, so the PR leaves "asked for your review".
        let pr = Pr { number: 7, author: "sam".into(), requested: vec!["Maya".into()], reviews: vec![("lena".into(), "APPROVED".into()), ("maya".into(), "CHANGES_REQUESTED".into())], changes_by: vec!["maya".into()], approved_by: vec!["lena".into()], review_decision: "CHANGES_REQUESTED".into(), ..Default::default() };
        let mut i = other_item(&pr, Kind::ReviewRequest);
        reviewed(&mut i, "maya", "APPROVED");
        assert_eq!(i.pr.verdict_of("MAYA"), Some("APPROVED"));
        assert_eq!((i.pr.approved_by.len(), i.pr.changes_by.len(), i.pr.review_decision.as_str()), (2, 0, "APPROVED"));
        assert!(i.pr.requested.is_empty());
        assert_eq!((i.kind, i.ball, i.why.as_str(), i.action), (Kind::Team, Ball::Ready, "Approved", None));

        // Requesting changes after approving takes the approval back.
        reviewed(&mut i, "maya", "CHANGES_REQUESTED");
        assert_eq!((i.pr.approved_by.clone(), i.pr.review_decision.as_str()), (vec!["lena".to_string()], "CHANGES_REQUESTED"));
    }
}
