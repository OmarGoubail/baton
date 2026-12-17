# States in Baton

This document lists each state in the app. It tells where the state lives, which bad
combinations or missed transitions we found, and what the fix is. Line numbers in "Found"
refer to master at `8134298`. Names in "Fix" refer to the code after the fix.

Rule: the app must not show a state that cannot be true. Where two fields told one story,
one enum now tells it. Each variant carries its own data, and methods do the transitions.

The state machines are in `app/src/states.rs` (`Sends`, `SyncState`, `allowed`, `merge`,
`bar`) and `core/src/lib.rs` (`PrState`).

## 1. PR lifecycle

| State | Where it lives | Found | Fix |
|---|---|---|---|
| Open, merged or closed | `Pr.state`, a `String` (`core/src/lib.rs:92`) | Any string fit: `""`, `OPEN`, a typo. Each reader decided what an unknown word meant. | `PrState { Open, Merged, Closed }`. It reads and writes GitHub's words, so old snapshots still load. `""` reads as Open. |
| Auto-merge on | Not stored | The bar offered "Merge when CI passes" again after you turned it on. A second request did nothing useful. | `Pr.auto_merge`, read from the sync (`autoMergeRequest`) and from REST (`auto_merge`). The bar shows "Merges when CI passes" in place of the button. |
| Merged after you press Merge | `Msg::Sent` (`app/src/main.rs:1297`) | The handler removed the PR from the snapshot. The PR page reads its PR from the snapshot, so the page went blank. | The PR ends in place (`Pr::end`). `drop_ended` takes it from the lists but keeps it on the open page. |
| Merged or closed while its page is open | Sync result (`app/src/main.rs:1171`) | The sync lists only open PRs. It dropped the open page's PR, and the page went blank. | The sync keeps the open page's PR. When that PR is missing from the sync, the app reads it again from GitHub, so the page shows "Merged" or "Closed". |
| Draft PR | `Pr.draft` | The bar offered Merge on a draft PR. GitHub refuses that. | `states::merge` gives `Merge::No` for a draft. `allowed` refuses a merge draft. |

```mermaid
stateDiagram-v2
    [*] --> Open
    Open --> Merged: merge (Baton or GitHub)
    Open --> Closed: close
    Merged --> [*]
    Closed --> [*]
    note right of Open: auto_merge can be on only here
```

## 2. Your verdict and what the review bar offers

| State | Where it lives | Found | Fix |
|---|---|---|---|
| Your verdict | `Pr.reviews`, `approved_by`, `changes_by`, `review_decision` | The bar hid Approve after you approved, but the A key still opened an Approve draft (`app/src/main.rs:1641`, `:899`). | `states::allowed` is the one rule. The bar, the A, N, R and M keys, and ⌘Enter all ask it. |
| Your own PR | `Item.kind == Mine` (`app/src/pr.rs:408`) | A PR of yours opened from a link is `Kind::Team`. The bar offered Approve on it, and GitHub refuses that. The A key opened Approve on any PR of yours. The segmented control then showed "Comment" while the draft was Approve (`app/src/pr.rs:419`), so ⌘Enter sent another verdict than the one shown. | `yours()` also compares the author with the viewer. A verdict you cannot give drops out of the control, but the draft's own kind always shows. ⌘Enter refuses it with a reason. |
| Merged or closed | `Pr.state` | The bar hid its buttons on a merged PR. But M still opened a merge draft that the bar did not show, and ⌘Enter sent it. | `allowed` refuses merge, close and verdicts on an ended PR. `bar` gives `Bar::Ended`. |
| Merge now or later | `pr.rs:456` and `main.rs:1642` (two copies) | Two copies of the "ready" rule could drift. | One function, `states::merge`, gives `Now`, `WhenGreen`, `Queued` or `No`. |
| What the bar shows | Separate `if`s in `review_bar` | The bar mixed four facts: PR state, verdict, draft and send. You could press a button while a send was in flight. | `states::bar` returns one `Bar` value: `Ended`, `Sending`, `Review`, `Drafting` or `Buttons`. `review_bar` only draws it. |

```mermaid
stateDiagram-v2
    [*] --> Buttons
    Buttons --> Review: R, A or N (if allowed)
    Buttons --> Drafting: M or Close (if allowed)
    Review --> Sending: ⌘Enter (if allowed)
    Drafting --> Sending: ⌘Enter (if allowed)
    Review --> Buttons: Esc
    Drafting --> Buttons: Esc
    Sending --> Buttons: answer lands
    Sending --> Ended: merge or close lands
    Buttons --> Ended: GitHub says merged or closed
    Ended --> [*]
```

## 3. Sends

| State | Where it lives | Found | Fix |
|---|---|---|---|
| Idle, sending, sent, failed | `sending: HashMap<u32, String>` and `sent: HashMap<u32, Result>` (`app/src/main.rs:238`) | Two maps told one story. A PR could be in both, or in neither while a send ran. Nothing stopped a second send for the same PR (`main.rs:971`). Its answer then cleared the first send's spinner. | `Sends`, one map of `SendState { Sending { kind, doing }, Done(result) }`. `start` refuses a second send for the same PR. `finish` ignores an answer for a send that is not in flight. |
| ⌘Enter that cannot go out | `send_draft` (`main.rs:971`) | `send_draft` took the draft first and checked later. A refused send lost your text. | `send_draft` checks `allowed` and `Sends` first. When either says no, the draft stays open with its text, and the notice tells why. |
| Description save failed | `send_draft` (`main.rs:997`) | The new description shows at once. When the save failed, the page kept the text that GitHub does not have. | After a failed save, the app reads the PR again, and the page shows GitHub's text. |
| Merge, close, auto-merge landed | `Msg::Sent` | Only Approve and Request changes updated the shown PR. | Each kind now moves the PR: merge and close end it, auto-merge sets `auto_merge`. Then the app reads the PR from GitHub to confirm. |

```mermaid
stateDiagram-v2
    [*] --> None
    None --> Sending: start
    Done --> Sending: start
    Sending --> Sending: start (refused)
    Sending --> Done: finish(result)
    Done --> Done: finish (ignored)
```

## 4. Sync

| State | Where it lives | Found | Fix |
|---|---|---|---|
| Idle, running, failed | `syncing: bool` and a one-off `notice` (`main.rs:548`, `:1190`) | A sync that started before your approval landed returned the old PR, and it overwrote the verdict you just saw. A second sync request while one ran was dropped, so nothing read GitHub again. | `SyncState { Idle, Running { stale }, Failed(msg) }`. A request while a sync runs marks it stale. A stale result is dropped, and a new sync starts. |
| Failed | `notice` only | After a failed sync, the sidebar still said "Synced 3 min ago" in green. The next notice hid the error. | The sidebar shows a red dot and "Sync failed" until a sync succeeds. The notice still has the full message. |
| Rate limited | Not separate | GitHub's rate-limit message comes through as a failed sync. | Shown as `Failed` with GitHub's message. No separate state, because the response is the same: try again later. |

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Running: request
    Failed --> Running: request
    Running --> Running: request (marks stale)
    Running --> Idle: lands, current, ok
    Running --> Failed: lands, current, error
    Running --> Running: lands stale (drop, start again)
```

## 5. Drafts

| State | Where it lives | Found | Fix |
|---|---|---|---|
| No draft or one draft | `draft: Option<Draft>` | Good as one `Option`: only one draft can be open. | No change. |
| Draft for a page you left | `go`, `restore`, `show_pr` (`main.rs:582`, `:605`) | A draft stayed open after Back, a jump, or opening another PR. The new page did not show it, but ⌘Enter sent it and Esc dropped it. | `leave()` parks the draft in the database and closes it on each move. Opening the same draft again finds the text. |
| Discard of a comment draft | `discard_draft` | The function called `refresh_notes` twice. | Called once. |

## 6. Background fetches

| State | Where it lives | Found | Fix |
|---|---|---|---|
| Detail (checks, comments, conversation) | `detail: Option<Detail>`, `Msg::Detail` | The answer is tagged with its PR, and only the open PR takes it. No bad combination found. | No change. |
| PR refresh | `Msg::Refreshed` | It does not recompute the ball and reason for an open PR. The next sync does that. | Left as is. |
| Briefs | `briefing`, `failed_briefs`, `briefs` | A brief that failed once does not retry, even after a new commit, until restart (`main.rs:1207`). | Left as is: it saves model cost. Noted here. |
| Thread catch-up | `fetching` with `thread:` keys | Cleared on each answer. No bad combination found. | No change. |
| Images | `fetching`, `images` (`main.rs:1228`) | The URL stayed in `fetching` after the answer. A failed download could not try again until restart. | The answer clears the URL. The next open of the PR tries again. |
| Videos | `fetching`, `videos` | Cleared on each answer. A failed download is stored as `None` and shows as failed. | No change. |
| PR fetched by number | `Msg::Fetched` | It opens the PR even if you went somewhere else while it loaded. | Left as is: you asked for that PR. |

## 7. Screens, navigation and overlays

| State | Where it lives | Found | Fix |
|---|---|---|---|
| Screen and view, Back and Forward | `screen`, `view`, `back`, `forward` | Good: `go`, `go_back` and `go_forward` are the only moves. | Each move now calls `leave()`. |
| Peek | `peek: bool` | `open_pr` did not close the peek. It stayed on when you came back. | `open_pr` and `leave()` close it. |
| Media viewer | `media: Option<String>` (`main.rs:1452`) | The viewer draws only on the PR page. But after Back, it still took Esc and Space on other screens. | `leave()` and a PR change close it. |
| Ask chat | `ask: Option<AskChat>` | Tagged with its PR, and cleared when the PR changes. | No change. |
| Help and palette | `help`, `palette` | Independent overlays. No bad combination found. | No change. |
| Selected PR on Home | `selected` | A draft for PR A stays open when you select PR B with J or K. The inspector then hides it, but ⌘Enter sends it. | Left as is. A fix needs each list's selection change to park the draft; that touches many call sites. Noted for later. |

## 8. Description band and diff scroll

| State | Where it lives | Found | Fix |
|---|---|---|---|
| Band shown, band scroll, diff at top | `show_desc`, `intro_scroll`, `intro_h`, `diff_top` | `intro_scroll` only counts while `show_desc` is true. Each place that sets `show_desc` to true also resets the scroll (`show_intro`, wheel). Commit `8134298` fixed the handoff. | No change. An enum (`Band::Shown(scroll)` or `Band::Hidden`) would fit, but each writer already keeps the pair right. |

## 9. Other notes

- The 5-minute timer sends `Msg::Synced(Err("tick"))`. A real error can not be "tick", so this
  works, but a separate `Msg::Tick` would read more clearly. Left as is.
- While a send for a PR is in flight, ⌘Enter for another draft on the same PR waits. You can
  still write the draft.

## Tests

`app/src/states.rs`:

- `approve_goes_once_you_approved`: Approve is refused and not offered after you approve.
- `no_verdict_on_your_own_pr`: no verdict on your own PR, and an Approve draft shows as Approve.
- `nothing_merges_twice`: no merge, close or verdict on a merged PR, no second auto-merge, no merge of a draft.
- `one_send_per_pr`: a second send for the same PR is refused, and a late answer changes nothing.
- `a_sync_that_read_github_before_a_send_is_dropped`: a stale sync is dropped, and a failed sync is shown as failed.

`core/src/lib.rs`:

- `pr_state_reads_old_snapshots_and_keeps_githubs_words`: old snapshots read as open, and ending a PR turns auto-merge off.
