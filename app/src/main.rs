//! Baton: every PR you care about, sorted by who has the ball.
//! Reads the snapshot `baton-core` writes, syncs every 60 s in the background, and writes AI
//! briefs two at a time. Nothing goes out (Slack, threads, reviews) until you press ⌘Enter.
//! ⌘= / ⌘- zoom and ⌘0 resets.
//! `baton-app --snap home.png --size 1440x900` renders the saved snapshot headless.

mod everything;
mod home;
mod overlays;
mod pod;
mod pr;
mod settings;
mod states;
mod theme;

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{SystemTime, UNIX_EPOCH};

use baton_core::{Action, Ball, Brief, Item, Kind, Snapshot};
use rune::{App, AppSpec, Color, Cx, El, Image, ImageCache, Key, KeyEvent, Modifier, PointerButton, TextEdit, Tx, Waker, el, oklch, row, text};
use baton_core::act::Verdict;
use baton_core::ask::Scope;
use rune_kit::diff::LineRange;
use rune_kit::{FileNode, TreeModel};
use rune_kit::Kit;
use rune_kit::diff::DiffState;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Screen {
    Home,
    Pod,
    Pr,
    Settings,
}

/// What the home screen lists.
#[derive(Clone, PartialEq, Debug)]
pub enum View {
    /// Your move, then every workstream.
    Everything,
    YourMove,
    /// Your PRs where this one has the ball, by workstream.
    Ball(Ball),
    /// One workstream's PRs, by its title.
    Workstream(String),
    /// A section's PRs, by its id (on the Pod screen).
    Section(String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DraftKind {
    Action,
    Approve,
    RequestChanges,
    /// A review comment on some lines, written under them.
    Comment,
    /// A review that only comments.
    Review,
    /// Merging, as GitHub's "Squash and merge" or "Rebase and merge" (Baton offers no merge commits).
    Squash,
    Rebase,
    /// A squash GitHub runs once CI and reviews pass (`gh pr merge --auto`).
    AutoSquash,
    /// Closing the PR without merging.
    Close,
    /// The PR's description, edited in place.
    Body,
    /// A new comment in the PR's conversation.
    Note,
    /// One of your comments, edited in place; `Draft::target` is its ID.
    Edit(baton_core::detail::Place),
    /// A message to the workstream thread of `Draft::pr`, written in its catch-up card.
    Thread,
    /// A reply in a review thread, written under it; `Draft::target` is the thread's first comment.
    Reply,
    /// Marking a review thread resolved (true) or open again (false); `Draft::target` as for Reply.
    Resolve(bool),
}

impl DraftKind {
    fn key(self) -> &'static str {
        match self {
            DraftKind::Action => "action",
            DraftKind::Approve => "approve",
            DraftKind::RequestChanges => "changes",
            DraftKind::Comment => "comment",
            DraftKind::Review => "review",
            DraftKind::Squash => "squash",
            DraftKind::Rebase => "rebase",
            DraftKind::AutoSquash => "autosquash",
            DraftKind::Close => "close",
            DraftKind::Body => "body",
            DraftKind::Note => "note",
            DraftKind::Edit(_) => "edit",
            DraftKind::Thread => "thread",
            DraftKind::Reply => "reply",
            DraftKind::Resolve(_) => "resolve",
        }
    }
}

impl Draft {
    /// Where the draft is kept: one per comment for drafts that belong to one.
    fn key(&self) -> String {
        match self.kind {
            DraftKind::Reply | DraftKind::Edit(_) => format!("{}:{}", self.kind.key(), self.target),
            k => k.key().to_string(),
        }
    }
}

pub struct Draft {
    pub pr: u32,
    pub kind: DraftKind,
    pub edit: TextEdit,
    /// For a comment: the file and its first and last new-side lines.
    pub at: Option<(String, u32, u32)>,
    /// For an edit: the comment's ID.
    pub target: u64,
}

/// What the PR page loads when it opens.
pub struct Detail {
    pub pr: u32,
    pub checks: Vec<baton_core::Check>,
    pub comments: Vec<baton_core::Comment>,
    /// Top-level comments and reviews, oldest first.
    pub conversation: Vec<baton_core::Comment>,
}

enum Msg {
    Synced(Result<Snapshot, String>),
    Brief(u32, Result<Brief, String>),
    /// A send finished: the PR, the draft's kind and target, and what GitHub (or the thread) said.
    Sent(u32, DraftKind, u64, Result<String, String>),
    Detail(u32, Vec<baton_core::Check>, Vec<baton_core::Comment>, Vec<baton_core::Comment>),
    Image(String, Vec<u8>),
    /// A video from a PR body, downloaded to Baton's cache, or None when it couldn't be.
    Video(String, Option<std::path::PathBuf>),
    Teams(Vec<(String, String)>),
    TeamMembers(Vec<String>),
    Answer(u32, usize, Result<String, String>),
    /// A thread's catch-up, read from its export; None when Amp couldn't export it.
    CatchUp(String, Option<baton_core::threads::CatchUp>),
    /// A PR Baton didn't track, fetched to open it.
    Fetched(u32, Result<Item, String>),
    /// The open page's PR as GitHub has it now.
    Refreshed(Result<baton_core::Pr, String>),
}

/// One question in an Ask chat, what it was about, and its answer once it comes.
pub struct Turn {
    pub scope: Scope,
    pub q: String,
    pub a: Option<Result<String, String>>,
}

/// ⌘L: a private chat about the open PR.
pub struct AskChat {
    pub pr: u32,
    pub scope: Scope,
    pub edit: TextEdit,
    pub turns: Vec<Turn>,
}

pub struct State {
    pub snap: Snapshot,
    pub screen: Screen,
    pub view: View,
    /// Where Back (Esc, the mouse back button) and Forward go.
    back: Vec<(Screen, View, u32)>,
    forward: Vec<(Screen, View, u32)>,
    /// ⌘ is held: the sidebar shows each row's shortcut.
    pub cmd_held: bool,
    /// ⌘K: find a PR by number, title or link; the row picked with ↑ / ↓.
    pub palette: Option<(TextEdit, usize)>,
    /// PRs opened from a link or ⌘K that Baton doesn't track; each sync keeps them.
    fetched: HashSet<u32>,
    pub selected: u32,
    pub pod_selected: u32,
    pub diff: DiffState,
    pub diff_for: u32,
    pub detail: Option<Detail>,
    pub files: TreeModel<FileNode<pr::FileRow>>,
    /// The PR page's files show as a tree (else a flat list).
    pub tree_view: bool,
    /// The PR page shows the description section instead of the diff.
    pub show_desc: bool,
    /// Space: the selected PR floats in the centre of the window.
    pub peek: bool,
    /// An image or video from the description, open large in a floating window, by its URL.
    pub media: Option<String>,
    /// Long comments opened with Show all, by id.
    pub expanded: HashSet<u64>,
    /// A PR opened from a link or ⌘K that Baton is still reading from GitHub: its page shows
    /// at once in a loading state, with GitHub's error if the read fails.
    pub opening: Option<(u32, Option<String>)>,
    /// Resolved review threads opened to read, by their first comment's id.
    pub open_resolved: HashSet<u64>,
    pub ask: Option<AskChat>,
    /// ?: the keys this screen takes.
    pub help: bool,
    /// Lines picked in the diff's gutter: C comments on them.
    pub line_sel: Option<LineRange>,
    pub show_comments: bool,
    /// The PR page's side panel: 0 Details, 1 Comments.
    pub side_tab: usize,
    pub show_bots: bool,
    pub images: HashMap<String, Image>,
    /// Videos from PR bodies by URL, once downloaded; a failed download is None.
    pub videos: HashMap<String, Option<rune::Player>>,
    /// Catch-ups for workstream threads and their PRs' threads, by thread ID.
    pub catch_ups: HashMap<String, baton_core::threads::CatchUp>,
    image_cache: Option<ImageCache>,
    fetching: HashSet<String>,
    pub draft: Option<Draft>,
    pub notice: String,
    /// The PR row under the mouse: ⌘C copies it.
    pub hovered: u32,
    pub sync: states::SyncState,
    /// UI zoom, 1 unzoomed: ⌘= and ⌘- step it, ⌘0 resets it.
    pub zoom: f32,
    pub briefs: HashMap<u32, Brief>,
    pub sections: Vec<baton_core::sections::Section>,
    /// The Everything view's groups, top to bottom, and their names as Settings edits them.
    pub groups: Vec<baton_core::sections::Group>,
    pub group_names: Vec<TextEdit>,
    pub settings_tab: usize,
    /// The section Settings is editing, and its name and new-member fields.
    pub editing: usize,
    pub sec_name: TextEdit,
    pub member_add: TextEdit,
    pub model_edit: TextEdit,
    pub slack_edit: TextEdit,
    pub repo_edit: TextEdit,
    pub checkout_edit: TextEdit,
    pub rules_edit: TextEdit,
    pub teams: Vec<(String, String)>,
    pub theme: String,
    pub scheme: String,
    pub font: String,
    pub text_size: f32,
    /// The Settings dropdown that is open.
    pub open_select: Option<String>,
    /// The diff is scrolled to its very top, so a wheel up goes back to the description.
    pub diff_top: std::rc::Rc<std::cell::Cell<bool>>,
    /// Set while the PR view builds the diff; see `pr::view`.
    pub sticky_probe: std::rc::Rc<std::cell::Cell<Option<bool>>>,
    /// How far the description and conversation have scrolled up over the diff, and their
    /// height as last laid out: the wheel moves them first, then the diff.
    pub intro_scroll: f32,
    pub intro_h: std::rc::Rc<std::cell::Cell<f32>>,
    /// Where each conversation item sits in the description band, by comment id, as last laid
    /// out. Only the view can read layout, so it writes these for the Comments tab's clicks.
    pub conv_at: std::rc::Rc<std::cell::RefCell<HashMap<u64, f32>>>,
    /// How far each list (by screen and view) is scrolled, so Back from a PR lands where you were.
    pub list_scroll: std::rc::Rc<std::cell::RefCell<HashMap<String, f32>>>,
    pub briefing: HashSet<u32>,
    /// Each PR's send: in flight, or how the last one ended.
    pub sends: states::Sends,
    failed_briefs: HashSet<u32>,
    tx: Option<Sender<Msg>>,
    rx: Option<Receiver<Msg>>,
    waker: Option<Waker>,
}

impl State {
    pub fn item(&self, n: u32) -> Option<&Item> {
        self.snap.get(n)
    }

    pub fn selected_item(&self) -> Option<&Item> {
        self.item(self.selected).or_else(|| self.snap.your_move().first().copied())
    }

    /// Everyone's PRs in any section.
    fn followed(&self) -> Vec<&Item> {
        self.snap.items.iter().filter(|i| i.kind == Kind::Team || (i.kind == Kind::ReviewRequest && self.snap.members.contains(&i.pr.author))).collect()
    }

    /// The section the Pod screen shows: the one in the view, else the first.
    pub fn current_section(&self) -> Option<&baton_core::sections::Section> {
        match &self.view {
            View::Section(id) => self.sections.iter().find(|x| &x.id == id),
            _ => None,
        }
        .or(self.sections.first())
    }

    pub fn section_prs(&self, id: &str) -> Vec<&Item> {
        let Some(sec) = self.sections.iter().find(|x| x.id == id) else { return Vec::new() };
        self.followed().into_iter().filter(|i| sec.members.iter().any(|m| m.eq_ignore_ascii_case(&i.pr.author))).collect()
    }

    /// The section's PRs in the order its page shows them: grouped by person, without yours.
    /// Copies the PR as "#123 GitHub Graphite +507/-3 — Title", with GitHub and Graphite as
    /// links, which is how Slack pastes it. Apps that take only text get the two URLs in place.
    pub fn copy_pr(&mut self, num: u32, tx: &mut Tx) {
        let Some(i) = self.item(num) else { return };
        let (html, text) = pr_line(i, "");
        tx.copy_formats(rune::ClipboardOffer::new().html(html).text(text));
        self.notice = format!("Copied #{num}");
    }

    /// The PRs in `num`'s stack in merge order, bottom first. Empty when it isn't stacked.
    pub fn stack_of(&self, num: u32) -> Vec<&Item> {
        let Some(bottom) = self.item(num).and_then(|i| i.stack.as_ref()).map(|st| st.bottom) else { return Vec::new() };
        let mut prs: Vec<&Item> = self.snap.items.iter().filter(|i| i.stack.as_ref().is_some_and(|st| st.bottom == bottom)).collect();
        prs.sort_by_key(|i| (i.stack.as_ref().map_or(0, |st| st.pos), i.pr.number));
        prs
    }

    /// Copies `num`'s whole stack: a line naming it, then each PR as ⌘C copies one, bottom
    /// first, in the order they merge. A PR that isn't stacked copies alone.
    pub fn copy_stack(&mut self, num: u32, tx: &mut Tx) {
        let prs = self.stack_of(num);
        if prs.len() < 2 {
            return self.copy_pr(num, tx);
        }
        let name = prs.iter().find_map(|i| i.workstream.as_ref().map(|w| w.title.clone())).unwrap_or_else(|| "Stack".into());
        let base = prs[0].pr.base.clone();
        let head = format!("{name}: {} PRs into {base}, review bottom first", prs.len());
        let esc = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let (mut html, mut text) = (vec![esc(&head)], vec![head]);
        for i in &prs {
            let (h, t) = pr_line(i, "");
            html.push(h);
            text.push(t);
        }
        // One block per line, as a browser copies paragraphs; Slack keeps their links.
        let body: String = html.iter().map(|l| format!("<div>{l}</div>")).collect();
        tx.copy_formats(rune::ClipboardOffer::new().html(format!("<html><body>{body}</body></html>")).text(text.join("\n")));
        self.notice = format!("Copied the stack: {} PRs", prs.len());
    }

    pub fn pod(&self) -> Vec<&Item> {
        let Some(sec) = self.current_section() else { return Vec::new() };
        let prs = self.section_prs(&sec.id);
        sec.members
            .iter()
            .filter(|m| !m.eq_ignore_ascii_case(&self.snap.viewer))
            .flat_map(|m| prs.iter().copied().filter(move |i| i.pr.author.eq_ignore_ascii_case(m)))
            .collect()
    }

    pub fn open_settings(&mut self, tab: usize) {
        self.settings_tab = tab;
        if self.screen != Screen::Settings {
            self.go(Screen::Settings, View::Everything);
        }
        if tab == 2 && self.teams.is_empty() {
            self.spawn(|| Msg::Teams(baton_core::sections::my_teams()));
        }
        if tab == 2 {
            if let View::Section(id) = self.back.last().map(|b| b.1.clone()).unwrap_or(View::Everything) {
                if let Some(i) = self.sections.iter().position(|x| x.id == id) {
                    self.edit_section(i);
                    return;
                }
            }
            self.edit_section(self.editing.min(self.sections.len().saturating_sub(1)));
        }
    }

    pub fn edit_section(&mut self, i: usize) {
        self.editing = i;
        self.sec_name = TextEdit::new(self.sections.get(i).map_or(String::new(), |x| x.name.clone()));
        self.member_add = TextEdit::new(String::new());
    }

    /// Saves sections; a change of people also syncs, so their PRs come in.
    pub fn reload_groups(&mut self) {
        self.groups = baton_core::sections::groups(&self.sections);
        self.group_names = self.groups.iter().map(|g| TextEdit::new(g.name.clone())).collect();
    }

    pub fn save_groups(&mut self) {
        baton_core::sections::save_groups(&self.groups);
    }

    /// Moves group `i` one place up or down.
    pub fn move_group(&mut self, i: usize, up: bool) {
        let j = if up { i.checked_sub(1) } else { (i + 1 < self.groups.len()).then_some(i + 1) };
        if let Some(j) = j {
            self.groups.swap(i, j);
            self.group_names.swap(i, j);
            self.save_groups();
        }
    }

    pub fn reset_groups(&mut self) {
        baton_core::db::set_setting("everything", "");
        self.reload_groups();
    }

    /// The Everything view: each group's PRs, every PR in the first group that takes it.
    /// Hidden groups still claim theirs. Within a group, your move first.
    pub fn everything(&self) -> Vec<(usize, Vec<&Item>)> {
        use baton_core::sections::Rule;
        let mut taken: HashSet<u32> = HashSet::new();
        let mut out = Vec::new();
        for (gi, g) in self.groups.iter().enumerate() {
            let mut prs: Vec<&Item> = self
                .snap
                .items
                .iter()
                .filter(|i| !taken.contains(&i.pr.number))
                .filter(|i| match &g.rule {
                    Rule::Mine => i.kind == Kind::Mine,
                    Rule::Section(id) => i.kind != Kind::Mine && self.sections.iter().find(|s| &s.id == id).is_some_and(|s| s.members.iter().any(|m| m.eq_ignore_ascii_case(&i.pr.author))),
                    Rule::ReviewRequests => i.kind == Kind::ReviewRequest,
                    Rule::Rest => true,
                })
                .collect();
            taken.extend(prs.iter().map(|i| i.pr.number));
            prs.retain(|i| (!g.only_yours || i.ball == Ball::You) && (!g.hide_drafts || !i.pr.draft));
            // Stacks stay together, bottom first; a stack with any PR waiting on you comes first.
            let key = |i: &Item| i.stack.as_ref().map_or((i.pr.number, 0), |st| (st.bottom, st.pos));
            let yours: HashSet<u32> = prs.iter().filter(|i| i.ball == Ball::You).map(|i| key(i).0).collect();
            prs.sort_by_key(|i| (!yours.contains(&key(i).0), key(i)));
            if !g.hidden {
                out.push((gi, prs));
            }
        }
        out
    }

    pub fn save_sections(&mut self, resync: bool) {
        baton_core::sections::save(&self.sections);
        self.reload_groups();
        if resync {
            self.sync_now();
        }
    }

    pub fn new_section(&mut self) {
        let id = format!("s{}", baton_core::db::now());
        self.sections.push(baton_core::sections::Section { id, name: "New section".into(), members: Vec::new() });
        self.save_sections(false);
        let i = self.sections.len() - 1;
        self.settings_tab = 2;
        if self.screen != Screen::Settings {
            self.go(Screen::Settings, View::Everything);
        }
        if self.teams.is_empty() {
            self.spawn(|| Msg::Teams(baton_core::sections::my_teams()));
        }
        self.edit_section(i);
        self.sec_name.focused = true;
    }

    fn add_members(&mut self, who: Vec<String>) {
        let Some(sec) = self.sections.get_mut(self.editing) else { return };
        for w in who {
            let w = w.trim().trim_start_matches('@').to_string();
            if !w.is_empty() && !sec.members.iter().any(|m| m.eq_ignore_ascii_case(&w)) {
                sec.members.push(w);
            }
        }
        self.save_sections(true);
    }

    pub fn add_member(&mut self) {
        let text = std::mem::take(&mut self.member_add.text);
        self.member_add = TextEdit::new(String::new());
        self.add_members(text.split([',', ' ']).map(String::from).collect());
    }

    pub fn remove_member(&mut self, who: &str) {
        if let Some(sec) = self.sections.get_mut(self.editing) {
            sec.members.retain(|m| m != who);
        }
        self.save_sections(true);
    }

    pub fn import_team(&mut self, slug: &str) {
        let slug = slug.to_string();
        self.notice = format!("Adding the {slug} team…");
        self.spawn(move || Msg::TeamMembers(baton_core::sections::team_members(&slug).unwrap_or_default()));
    }

    pub fn delete_section(&mut self) {
        if self.editing < self.sections.len() {
            self.sections.remove(self.editing);
            self.save_sections(true);
            self.edit_section(self.editing.saturating_sub(1));
        }
    }

    fn spawn(&self, f: impl FnOnce() -> Msg + Send + 'static) {
        let (Some(tx), Some(w)) = (self.tx.clone(), self.waker.clone()) else { return };
        std::thread::spawn(move || {
            let _ = tx.send(f());
            w();
        });
    }

    /// Reads the open workstream's thread, and its PRs' threads, again in the background.
    pub fn catch_up(&mut self) {
        let View::Workstream(name) = &self.view else { return };
        if self.screen != Screen::Home {
            return;
        }
        let items = home::lane_items(self, name, None);
        let mut ids: Vec<String> = items.iter().filter_map(|i| i.workstream.as_ref().map(|w| w.id.clone())).take(1).collect();
        ids.extend(items.iter().filter_map(|i| i.thread.as_ref().map(|t| t.id.clone())));
        ids.dedup();
        for id in ids {
            if !self.fetching.insert(format!("thread:{id}")) {
                continue;
            }
            self.spawn(move || Msg::CatchUp(id.clone(), baton_core::threads::catch_up(&id)));
        }
    }

    /// ⌘K's matches for its query: a number matches PR numbers that start with it, anything
    /// else matches titles, authors and branches, all words in any order. Yours first.
    pub fn palette_hits(&self) -> Vec<&Item> {
        let Some((edit, _)) = &self.palette else { return Vec::new() };
        let q = edit.text.trim().trim_start_matches('#').to_lowercase();
        if q.is_empty() {
            return self.snap.your_move().into_iter().take(12).collect();
        }
        if let Some(n) = pr_number(&q) {
            let n = n.to_string();
            return self.snap.items.iter().filter(|i| i.pr.number.to_string().starts_with(&n)).take(12).collect();
        }
        let words: Vec<&str> = q.split_whitespace().collect();
        let mut hits: Vec<&Item> = self
            .snap
            .items
            .iter()
            .filter(|i| {
                let hay = format!("{} {} {}", i.pr.title, i.pr.author, i.pr.head).to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .collect();
        hits.sort_by_key(|i| i.kind != Kind::Mine);
        hits.truncate(12);
        hits
    }

    /// GitHub answered for a PR opened by number: fill its loading page in, or show why it
    /// failed. If you went elsewhere meanwhile, you stay there.
    fn fetched_pr(&mut self, n: u32, r: Result<Item, String>) {
        let here = self.screen == Screen::Pr && self.opening.as_ref().is_some_and(|o| o.0 == n);
        match r {
            Ok(i) => {
                self.fetched.insert(n);
                if self.item(n).is_none() {
                    self.snap.items.push(i);
                }
                if here {
                    self.show_pr(n);
                }
            }
            Err(e) if here => self.opening = Some((n, Some(e))),
            Err(e) => self.notice = format!("Couldn't open #{n}: {e}"),
        }
    }

    /// Opens a PR by number, fetching it first when Baton doesn't track it.
    pub fn find_pr(&mut self, n: u32) {
        self.palette = None;
        if self.item(n).is_some() {
            self.open_pr(n);
            return;
        }
        // The page opens now and fills in when GitHub answers.
        if self.screen == Screen::Pr && self.diff_for == n && self.opening.as_ref().is_some_and(|o| o.1.is_none()) {
            return;
        }
        if self.screen != Screen::Pr || self.diff_for != n {
            self.back.push(self.place());
            self.forward.clear();
        }
        self.leave();
        self.opening = Some((n, None));
        self.diff_for = n;
        self.detail = None;
        self.screen = Screen::Pr;
        self.spawn(move || Msg::Fetched(n, baton_core::fetch_pr(n)));
    }

    /// Enter in ⌘K: the picked row, else the number or link typed.
    pub fn palette_open(&mut self) {
        let Some((edit, pick)) = &self.palette else { return };
        let typed = pr_number(edit.text.trim().trim_start_matches('#'));
        let hits = self.palette_hits();
        let n = typed.filter(|n| hits.iter().all(|i| i.pr.number != *n) || hits.len() != 1).filter(|n| hits.iter().any(|i| i.pr.number == *n) || hits.is_empty())
            .or_else(|| hits.get(*pick).map(|i| i.pr.number))
            .or(typed);
        if let Some(n) = n {
            self.find_pr(n);
        }
    }

    pub fn sync_now(&mut self) {
        if self.tx.is_none() || !self.sync.request() {
            return;
        }
        self.spawn(|| Msg::Synced(baton_core::sync(&mut |_| {})));
    }

    /// Briefs every non-draft pod PR and your own PRs, two at a time, once per head commit.
    fn schedule_briefs(&mut self) {
        if std::env::var("BATON_BRIEFS").is_ok_and(|v| v == "0") || self.tx.is_none() {
            return;
        }
        let wanted: Vec<baton_core::Pr> = self
            .snap
            .items
            .iter()
            .filter(|i| !i.pr.draft && (i.kind == Kind::Mine || self.followed().iter().any(|p| p.pr.number == i.pr.number)))
            .filter(|i| !self.briefs.contains_key(&i.pr.number) && !self.briefing.contains(&i.pr.number) && !self.failed_briefs.contains(&i.pr.number))
            .map(|i| i.pr.clone())
            .collect();
        for pr in wanted.into_iter().take(2usize.saturating_sub(self.briefing.len())) {
            self.briefing.insert(pr.number);
            self.spawn(move || Msg::Brief(pr.number, baton_core::write_brief(&pr)));
        }
    }

    fn load_briefs(&mut self) {
        self.briefs = self.snap.items.iter().filter_map(|i| baton_core::load_brief(&i.pr).map(|b| (i.pr.number, b))).collect();
    }

    fn place(&self) -> (Screen, View, u32) {
        (self.screen, self.view.clone(), self.diff_for)
    }

    fn restore(&mut self, (screen, view, pr): (Screen, View, u32)) {
        self.leave();
        if screen == Screen::Pr {
            self.show_pr(pr);
        }
        self.screen = screen;
        self.view = view;
        self.drop_ended();
        self.catch_up();
    }

    /// Closes what belongs to the page you leave: the peek, the media viewer, and the draft,
    /// which the next page might not show while ⌘Enter would still send it.
    fn leave(&mut self) {
        self.opening = None;
        self.peek = false;
        self.media = None;
        self.park_draft();
    }

    /// Keeps the open draft in the database and closes it; opening the same draft again finds it.
    fn park_draft(&mut self) {
        self.save_draft();
        if self.draft.take().is_some_and(|d| d.kind == DraftKind::Comment) {
            self.refresh_notes();
        }
    }

    /// A PR found merged or closed stays while its page is open, and leaves the lists after.
    fn drop_ended(&mut self) {
        let keep = if self.screen == Screen::Pr { self.diff_for } else { 0 };
        self.snap.items.retain(|i| i.pr.is_open() || i.pr.number == keep);
    }

    /// Moves to a screen and view, remembering where you were for Back.
    pub fn go(&mut self, screen: Screen, view: View) {
        if self.screen == screen && self.view == view {
            return;
        }
        self.back.push(self.place());
        self.forward.clear();
        self.leave();
        self.screen = screen;
        self.view = view;
        self.drop_ended();
        self.catch_up();
        if screen == Screen::Pod {
            self.pod_selected = self.pod().first().map_or(0, |i| i.pr.number);
        }
        if screen == Screen::Home && !home::visible(self).contains(&self.selected) {
            self.selected = home::visible(self).first().copied().unwrap_or(self.selected);
        }
    }

    pub fn go_back(&mut self) {
        if let Some(p) = self.back.pop() {
            self.forward.push(self.place());
            self.restore(p);
        } else if self.screen != Screen::Home {
            self.leave();
            self.screen = Screen::Home;
        }
    }

    pub fn go_forward(&mut self) {
        if let Some(p) = self.forward.pop() {
            self.back.push(self.place());
            self.restore(p);
        }
    }

    /// Brings the description and conversation back above the diff, scrolled to their top.
    pub fn show_intro(&mut self) {
        self.show_desc = true;
        self.intro_scroll = 0.0;
    }

    pub fn open_pr(&mut self, n: u32) {
        if self.screen != Screen::Pr || self.diff_for != n {
            self.back.push(self.place());
            self.forward.clear();
        }
        self.peek = false;
        self.show_pr(n);
    }

    fn show_pr(&mut self, n: u32) {
        if let Some(i) = self.item(n) {
            baton_core::db::mark_seen(&i.pr);
        }
        self.selected = n;
        self.pod_selected = n;
        // A page that was loading counts as new: it has no diff or notes yet.
        let changed = self.diff_for != n || self.opening.take().is_some();
        if let Some(i) = self.item(n) {
            self.diff = pr::diff_state(i);
            self.diff_for = n;
        }
        if changed {
            if self.draft.as_ref().is_some_and(|d| d.pr != n) {
                self.park_draft();
            }
            self.ask = None;
            self.media = None;
            self.show_desc = true;
            self.intro_scroll = 0.0;
            self.line_sel = None;
        }
        if changed || self.detail.as_ref().is_none_or(|d| d.pr != n) {
            self.detail = None;
            if let Some(pr) = self.item(n).map(|i| i.pr.clone()) {
                let p = pr.clone();
                self.spawn(move || Msg::Refreshed(baton_core::refresh(&p)));
                self.fetch_images(&pr.body);
                self.fetch_videos(&pr.body);
                self.spawn(move || Msg::Detail(pr.number, baton_core::detail::checks(&pr).unwrap_or_default(), baton_core::detail::comments(&pr).unwrap_or_default(), baton_core::detail::conversation(&pr).unwrap_or_default()));
            }
        }
        self.refresh_notes();
        self.screen = Screen::Pr;
    }

    /// Puts the brief's looks and the shown review comments under their lines, and rebuilds the file tree.
    pub fn refresh_notes(&mut self) {
        let comments = self.detail.as_ref().filter(|d| d.pr == self.diff_for).map(|d| d.comments.as_slice()).unwrap_or_default();
        let mut notes = pr::annotations(&self.diff, self.briefs.get(&self.diff_for), comments, self.show_comments, self.show_bots);
        // The comment you're writing sits under its last line.
        if let Some((path, _, end)) = self.draft.as_ref().filter(|d| d.kind == DraftKind::Comment && d.pr == self.diff_for).and_then(|d| d.at.as_ref()) {
            if let Some(f) = self.diff.file_index(path) {
                notes.push(rune_kit::diff::Annotation::new(f, rune_kit::diff::LineRef::new(rune_kit::diff::Side::New, *end), "draft"));
            }
        }
        self.diff.set_annotations(notes);
        self.files = pr::file_tree(&self.diff);
        if let Some(p) = self.diff.files().get(self.diff.visible_file()).map(|f| f.path().to_string()) {
            self.files.select(&p);
        }
    }

    pub fn toggle_comments(&mut self, bots: bool) {
        if bots {
            self.show_bots = !self.show_bots;
            self.show_comments |= self.show_bots;
        } else {
            self.show_comments = !self.show_comments;
        }
        self.refresh_notes();
    }

    /// Downloads the pictures in a PR description with your gh token, so private attachments load.
    /// Downloads the body's videos into Baton's cache with your GitHub token, as images are
    /// fetched: GitHub's attachment links need it, and the player plays a local file.
    fn fetch_videos(&mut self, body: &str) {
        for url in pr::video_urls(body) {
            if self.videos.contains_key(&url) || !self.fetching.insert(url.clone()) {
                continue;
            }
            self.spawn(move || {
                let id: String = url.rsplit('/').next().unwrap_or("video").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
                let dir = baton_core::home().join("media");
                let _ = std::fs::create_dir_all(&dir);
                for ext in ["mp4", "mov", "webm"] {
                    let p = dir.join(format!("{id}.{ext}"));
                    if p.exists() {
                        return Msg::Video(url, Some(p));
                    }
                }
                let token = std::process::Command::new("gh").args(["auth", "token"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
                let mut req = ureq::get(&url);
                if !token.is_empty() && url.starts_with("https://github.com/") {
                    req = req.header("Authorization", &format!("token {token}"));
                }
                let Ok(r) = req.call() else { return Msg::Video(url, None) };
                let ext = match r.body().mime_type().unwrap_or_default() {
                    "video/quicktime" => "mov",
                    "video/webm" => "webm",
                    _ => "mp4",
                };
                let mut bytes = Vec::new();
                let _ = std::io::Read::read_to_end(&mut std::io::Read::take(r.into_body().into_reader(), 300 << 20), &mut bytes);
                let p = dir.join(format!("{id}.{ext}"));
                let ok = !bytes.is_empty() && std::fs::write(&p, &bytes).is_ok();
                Msg::Video(url, ok.then_some(p))
            });
        }
    }

    fn fetch_images(&mut self, body: &str) {
        for url in pr::image_urls(body) {
            if self.images.contains_key(&url) || !self.fetching.insert(url.clone()) {
                continue;
            }
            self.spawn(move || {
                let token = std::process::Command::new("gh").args(["auth", "token"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
                let mut req = ureq::get(&url);
                if !token.is_empty() && url.starts_with("https://github.com/") {
                    req = req.header("Authorization", &format!("token {token}"));
                }
                let mut bytes = Vec::new();
                if let Ok(r) = req.call() {
                    let _ = std::io::Read::read_to_end(&mut std::io::Read::take(r.into_body().into_reader(), 20 << 20), &mut bytes);
                }
                Msg::Image(url, bytes)
            });
        }
    }

    /// Opens a draft review comment on the line the diff's + was pressed on.
    /// The picked lines as an Ask scope, else the file in view.
    fn ask_scope(&self) -> Scope {
        let path = |f: usize| self.diff.files().get(f).map(|x| x.path().to_string());
        if let Some(r) = self.line_sel {
            if let Some(path) = path(r.file) {
                let (a, b) = (r.start.line.min(r.end.line), r.start.line.max(r.end.line));
                return Scope::Lines { path, start: a, end: b };
            }
        }
        path(self.diff.visible_file()).map_or(Scope::Pr, |path| Scope::File { path })
    }

    /// ⌘L: opens the Ask chat on the picked lines or the file in view, keeping earlier turns.
    pub fn open_ask(&mut self) {
        let scope = self.ask_scope();
        let pr = self.diff_for;
        let chat = self.ask.get_or_insert_with(|| AskChat { pr, scope: Scope::Pr, edit: TextEdit::new(String::new()), turns: Vec::new() });
        chat.scope = scope;
        chat.edit.focused = true;
    }

    pub fn set_ask_scope(&mut self, n: usize) {
        let scope = match n {
            0 => match self.ask_scope() {
                s @ Scope::Lines { .. } => s,
                _ => return,
            },
            1 => match self.ask_scope() {
                Scope::Lines { path, .. } | Scope::File { path } => Scope::File { path },
                Scope::Pr => return,
            },
            _ => Scope::Pr,
        };
        if let Some(chat) = self.ask.as_mut() {
            chat.scope = scope;
            chat.edit.focused = true;
        }
    }

    pub fn send_ask(&mut self) {
        let Some(chat) = self.ask.as_mut() else { return };
        let q = chat.edit.text.trim().to_string();
        let Some(i) = self.snap.get(chat.pr).map(|i| i.pr.clone()) else { return };
        if q.is_empty() || chat.turns.last().is_some_and(|t| t.a.is_none()) {
            return;
        }
        let history: Vec<(String, String)> = chat.turns.iter().filter_map(|t| Some((t.q.clone(), t.a.clone()?.ok()?))).collect();
        let scope = chat.scope.clone();
        chat.turns.push(Turn { scope: scope.clone(), q: q.clone(), a: None });
        chat.edit = TextEdit::new(String::new());
        chat.edit.focused = true;
        let (n, idx) = (chat.pr, chat.turns.len() - 1);
        self.spawn(move || Msg::Answer(n, idx, baton_core::ask::ask(&i, &scope, &history, &q)));
    }

    /// Scrolls the diff to a file picked in the file tree or list. The description sits over
    /// the diff's top, so it closes first, or the jump would happen behind it.
    pub fn go_to_file(&mut self, n: usize, tx: &mut Tx) {
        self.show_desc = false;
        self.diff.scroll_to_file(n, tx);
    }

    /// Scrolls the diff to `path:line`, as an answer or the brief cites it.
    pub fn jump_to(&mut self, path: &str, line: u32, tx: &mut Tx) {
        let files = self.diff.files();
        let Some(f) = self.diff.file_index(path).or_else(|| files.iter().position(|x| x.path().ends_with(path) || path.ends_with(x.path()))) else {
            self.notice = format!("{path} isn't in this PR's diff");
            return;
        };
        let p = files[f].path().to_string();
        self.show_desc = false;
        self.diff.scroll_to_line(f, rune_kit::diff::LineRef::new(rune_kit::diff::Side::New, line), tx);
        self.files.select(&p);
    }

    /// From the Comments tab: a line thread opens in the diff, with comments shown; anything
    /// else (a PR comment, a review, an outdated thread) in the conversation above the diff.
    pub fn jump_to_comment(&mut self, id: u64, tx: &mut Tx) {
        let Some(d) = self.detail.as_ref().filter(|d| d.pr == self.diff_for) else { return };
        // A resolved thread you jump to opens, so you land on what it says.
        if d.comments.iter().any(|c| c.id == id && c.resolved) && self.open_resolved.insert(id) {
            self.refresh_notes();
        }
        let Some(d) = self.detail.as_ref().filter(|d| d.pr == self.diff_for) else { return };
        let line = d.comments.iter().find(|c| c.id == id).filter(|c| pr::placed(self, c)).map(|c| (c.path.clone(), c.line, c.author.clone()));
        // An outdated thread whose file is in the diff sits at the top of that file.
        let outdated = d.comments.iter().find(|c| c.id == id && c.line == 0).and_then(|c| pr::file_top(&self.diff, &c.path).map(|at| (at, c.author.clone())));
        if let Some(((f, at), author)) = outdated {
            let bot = pr::is_bot(&author);
            if !self.show_comments || (bot && !self.show_bots) {
                self.show_comments = true;
                self.show_bots |= bot;
                self.refresh_notes();
            }
            self.show_desc = false;
            self.diff.scroll_to_line(f, at, tx);
            if let Some(p) = self.diff.files().get(f).map(|x| x.path().to_string()) {
                self.files.select(&p);
            }
            return;
        }
        if let Some((path, line, author)) = line {
            let bot = pr::is_bot(&author);
            if !self.show_comments || (bot && !self.show_bots) {
                self.show_comments = true;
                self.show_bots |= bot;
                self.refresh_notes();
            }
            self.jump_to(&path, line, tx);
            return;
        }
        if !self.show_desc {
            self.show_intro();
        }
        // Scroll the description band so the comment sits near the top.
        let at = self.conv_at.borrow().get(&id).copied();
        self.intro_scroll = at.map_or(0.0, |y| (y - 16.0).clamp(0.0, self.intro_h.get()));
    }

    /// 1–3: jumps to the brief's numbered places to look.
    pub fn jump_to_look(&mut self, n: usize, tx: &mut Tx) {
        let Some(l) = self.briefs.get(&self.diff_for).and_then(|b| b.looks.get(n)).cloned() else { return };
        self.jump_to(&l.path, l.line, tx);
    }

    pub fn start_comment(&mut self, r: LineRange) {
        let Some(path) = self.diff.files().get(r.file).map(|f| f.path().to_string()) else { return };
        self.save_draft();
        let (a, b) = (r.start.line.min(r.end.line), r.start.line.max(r.end.line));
        let mut edit = TextEdit::new(String::new());
        edit.focused = true;
        self.show_desc = false;
        self.draft = Some(Draft { pr: self.diff_for, kind: DraftKind::Comment, edit, at: Some((path, a, b)), target: 0 });
        self.refresh_notes();
    }

    /// Switches the open review between comment, approve and request changes, keeping its text.
    pub fn set_verdict(&mut self, kind: DraftKind) {
        let n = self.diff_for;
        if let Err(e) = self.may_draft(n, kind) {
            self.notice = e;
            return;
        }
        match self.draft.as_mut() {
            Some(d) if d.pr == n && matches!(d.kind, DraftKind::Review | DraftKind::Approve | DraftKind::RequestChanges) => d.kind = kind,
            _ => self.start_draft(n, kind),
        }
    }

    /// Whether a `kind` draft for PR `n` makes sense now, or why not; see `states::allowed`.
    fn may_draft(&self, n: u32, kind: DraftKind) -> Result<(), String> {
        let i = self.item(n).ok_or_else(|| format!("#{n} isn't loaded"))?;
        states::allowed(i, &self.snap.viewer, kind)
    }

    /// Opens the draft for an item's next action: nothing is sent until ⌘Enter.
    pub fn start_draft(&mut self, n: u32, kind: DraftKind) {
        let Some(i) = self.item(n) else { return };
        // Merging drafts the squash commit's title, as GitHub's button does.
        let kind = if kind == DraftKind::Action && i.action == Some(Action::Merge) { DraftKind::Squash } else { kind };
        if let Err(e) = self.may_draft(n, kind) {
            self.notice = e;
            return;
        }
        let body = match kind {
            DraftKind::Action => match i.action {
                Some(Action::StartReview) => {
                    self.open_pr(n);
                    return;
                }
                _ => baton_core::draft(i),
            },
            DraftKind::Squash | DraftKind::Rebase | DraftKind::AutoSquash => format!("{} (#{n})", i.pr.title),
            DraftKind::Close => String::new(),
            DraftKind::Body => i.pr.body.clone(),
            DraftKind::Note | DraftKind::Edit(_) | DraftKind::Thread | DraftKind::Reply | DraftKind::Resolve(_) => String::new(),
            DraftKind::Approve | DraftKind::Comment | DraftKind::Review => String::new(),
            DraftKind::RequestChanges => self.briefs.get(&n).map(|b| b.looks.iter().map(|l| format!("- {}:{}: {}", l.path, l.line, l.note)).collect::<Vec<_>>().join("\n")).unwrap_or_default(),
        };
        self.save_draft();
        let body = baton_core::db::draft(n, kind.key()).unwrap_or(body);
        let mut edit = TextEdit::new(body);
        edit.focused = true;
        self.draft = Some(Draft { pr: n, kind, edit, at: None, target: 0 });
        // The draft shows beside the selected PR, so pressing a row's button selects it.
        if self.screen == Screen::Home {
            self.selected = n;
        }
    }

    /// Opens one of your comments for editing, starting from its text on GitHub.
    pub fn start_edit(&mut self, place: baton_core::detail::Place, id: u64, body: String) {
        self.save_draft();
        let mut edit = TextEdit::new(body);
        edit.focused = true;
        self.draft = Some(Draft { pr: self.diff_for, kind: DraftKind::Edit(place), edit, at: None, target: id });
        self.refresh_notes();
    }

    /// Opens a reply under the review thread that comment `top` starts.
    pub fn start_reply(&mut self, top: u64) {
        self.save_draft();
        let mut d = Draft { pr: self.diff_for, kind: DraftKind::Reply, edit: TextEdit::new(String::new()), at: None, target: top };
        d.edit = TextEdit::new(baton_core::db::draft(d.pr, &d.key()).unwrap_or_default());
        d.edit.focused = true;
        self.draft = Some(d);
        self.refresh_notes();
    }

    /// Asks to resolve (or reopen) the review thread that comment `top` starts; ⌘Enter sends it.
    pub fn start_resolve(&mut self, top: u64, resolved: bool) {
        self.save_draft();
        self.draft = Some(Draft { pr: self.diff_for, kind: DraftKind::Resolve(resolved), edit: TextEdit::new(String::new()), at: None, target: top });
        self.refresh_notes();
    }

    /// Fetches the PR's checks, review comments and conversation again.
    fn reload_detail(&mut self) {
        if let Some(pr) = self.item(self.diff_for).map(|i| i.pr.clone()) {
            self.spawn(move || Msg::Detail(pr.number, baton_core::detail::checks(&pr).unwrap_or_default(), baton_core::detail::comments(&pr).unwrap_or_default(), baton_core::detail::conversation(&pr).unwrap_or_default()));
        }
    }

    /// Keeps the open draft in the database, so it survives a restart until sent or discarded.
    fn save_draft(&self) {
        if let Some(d) = &self.draft {
            baton_core::db::put_draft(d.pr, &d.key(), &d.edit.text);
        }
    }

    pub fn discard_draft(&mut self) {
        if let Some(d) = self.draft.take() {
            baton_core::db::drop_draft(d.pr, &d.key());
            // Drafts drawn in the diff leave it, so its notes are rebuilt.
            if matches!(d.kind, DraftKind::Comment | DraftKind::Edit(_) | DraftKind::Reply | DraftKind::Resolve(_)) {
                self.refresh_notes();
            }
        }
    }

    /// ⌘Enter. The draft stays open, text and all, when it can't go out now: its PR left the
    /// lists, the PR changed so the draft no longer makes sense, or a send for it is in flight.
    pub fn send_draft(&mut self) {
        let Some((n, kind)) = self.draft.as_ref().map(|d| (d.pr, d.kind)) else { return };
        if let Err(e) = self.may_draft(n, kind) {
            self.notice = format!("Not sent: {e}");
            return;
        }
        if let Some(doing) = self.sends.doing(n) {
            self.notice = format!("Not sent yet: wait for “{doing}”");
            return;
        }
        let Some(item) = self.item(n).cloned() else { return };
        let Some(d) = self.draft.take() else { return };
        baton_core::db::drop_draft(d.pr, &d.key());
        if matches!(d.kind, DraftKind::Reply | DraftKind::Resolve(_)) {
            self.refresh_notes();
        }
        // A resolve names its thread by GitHub's node ID, which only the loaded comments know.
        let thread = self.detail.as_ref().and_then(|x| x.comments.iter().find(|c| c.id == d.target)).map(|c| c.thread.clone()).unwrap_or_default();
        let text = d.edit.text.clone();
        let at = d.at.clone();
        let doing = match d.kind {
            DraftKind::Action => match (item.action, &item.thread) {
                (Some(Action::AskSlackReview), _) => format!("Posting to #{}…", baton_core::act::slack_channel()),
                (_, Some(t)) => format!("Sending to {}…", t.title),
                _ => "Sending…".to_string(),
            },
            DraftKind::Approve => "Approving…".into(),
            DraftKind::RequestChanges => "Requesting changes…".into(),
            DraftKind::Review => "Submitting the review…".into(),
            DraftKind::Comment => "Posting the comment…".into(),
            DraftKind::Squash | DraftKind::Rebase => "Merging…".into(),
            DraftKind::AutoSquash => "Turning on merge when CI passes…".into(),
            DraftKind::Close => "Closing…".into(),
            DraftKind::Body => "Saving the description…".into(),
            DraftKind::Note => "Posting the comment…".into(),
            DraftKind::Edit(_) => "Saving your edit…".into(),
            DraftKind::Reply => "Posting the reply…".into(),
            DraftKind::Resolve(true) => "Resolving the thread…".into(),
            DraftKind::Resolve(false) => "Reopening the thread…".into(),
            DraftKind::Thread => format!("Sending to {}…", item.workstream.as_ref().map_or("the thread", |w| w.title.as_str())),
        };
        // The new description shows at once; the sync after the save confirms it.
        if d.kind == DraftKind::Body {
            if let Some(i) = self.snap.items.iter_mut().find(|i| i.pr.number == d.pr) {
                i.pr.body = text.clone();
            }
        }
        let target = d.target;
        self.notice = doing.clone();
        let _ = self.sends.start(d.pr, d.kind, doing);
        if d.kind == DraftKind::Comment {
            self.refresh_notes();
        }
        let pr = d.pr;
        let kind = d.kind;
        self.spawn(move || {
            Msg::Sent(pr, kind, target, match d.kind {
                DraftKind::Action => baton_core::act::send(&item, &text),
                DraftKind::Approve => baton_core::act::review(&item, Verdict::Approve, &text),
                DraftKind::RequestChanges => baton_core::act::review(&item, Verdict::RequestChanges, &text),
                DraftKind::Review => baton_core::act::review(&item, Verdict::Comment, &text),
                DraftKind::Squash => baton_core::act::merge(&item, true, false, &text),
                DraftKind::Rebase => baton_core::act::merge(&item, false, false, &text),
                DraftKind::AutoSquash => baton_core::act::merge(&item, true, true, &text),
                DraftKind::Close => baton_core::act::close(&item),
                DraftKind::Body => baton_core::detail::edit_body(&item.pr, &text),
                DraftKind::Note => baton_core::detail::post_note(&item.pr, &text),
                DraftKind::Edit(place) => baton_core::detail::edit_comment(&item.pr, place, target, &text),
                DraftKind::Reply => baton_core::detail::reply(&item.pr, target, &text),
                DraftKind::Resolve(_) if thread.is_empty() => Err("GitHub didn't say which thread this is; reload the PR".into()),
                DraftKind::Resolve(r) => baton_core::detail::set_resolved(&item.pr, &thread, r),
                DraftKind::Thread => match &item.workstream {
                    Some(w) => baton_core::act::to_thread(&w.id, &w.title, &text),
                    None => Err("This workstream has no thread".into()),
                },
                DraftKind::Comment => {
                    let (path, start, end) = at.unwrap_or_default();
                    baton_core::detail::post_comment(&item.pr, &path, start, end, &text)
                }
            })
        });
    }
}

fn setting(key: &str, default: &str) -> String {
    baton_core::db::setting(key).unwrap_or_else(|| default.to_string())
}

pub fn scheme(v: &str) -> rune::ColorScheme {
    match v {
        "dark" => rune::ColorScheme::Dark,
        "light" => rune::ColorScheme::Light,
        _ => rune::ColorScheme::System,
    }
}

fn init() -> State {
    let snap = baton_core::load().unwrap_or_default();
    let selected = snap.your_move().first().map_or(0, |i| i.pr.number);
    let mut s = State {
        snap,
        screen: Screen::Home,
        view: View::Everything,
        back: Vec::new(),
        forward: Vec::new(),
        cmd_held: false,
        palette: None,
        fetched: HashSet::new(),
        selected,
        pod_selected: 0,
        diff: DiffState::new(Vec::new()),
        diff_for: 0,
        detail: None,
        files: TreeModel::new(),
        tree_view: true,
        show_desc: true,
        peek: false,
        media: None,
        expanded: HashSet::new(),
        opening: None,
        open_resolved: HashSet::new(),
        ask: None,
        hovered: 0,
        help: false,
        line_sel: None,
        show_comments: true,
        side_tab: 0,
        show_bots: false,
        images: HashMap::new(),
        videos: HashMap::new(),
        catch_ups: HashMap::new(),
        image_cache: None,
        fetching: HashSet::new(),
        sends: states::Sends::default(),
        draft: None,
        notice: String::new(),
        sync: states::SyncState::Idle,
        zoom: 1.0,
        briefs: HashMap::new(),
        sections: baton_core::sections::load(),
        groups: Vec::new(),
        group_names: Vec::new(),
        settings_tab: 0,
        editing: 0,
        sec_name: TextEdit::new(String::new()),
        member_add: TextEdit::new(String::new()),
        model_edit: TextEdit::new(baton_core::brief_model().1),
        slack_edit: TextEdit::new(baton_core::act::slack_channel()),
        repo_edit: TextEdit::new(baton_core::db::setting("repo").unwrap_or_default()),
        checkout_edit: TextEdit::new(baton_core::db::setting("checkout").unwrap_or_default()),
        rules_edit: TextEdit::new(baton_core::db::setting("review_rules").unwrap_or_default()),
        teams: Vec::new(),
        theme: setting("theme", "baton"),
        scheme: setting("scheme", "system"),
        font: setting("font", "inter-sf"),
        text_size: setting("text_size", "1").parse().unwrap_or(1.0),
        open_select: None,
        diff_top: Default::default(),
        sticky_probe: Default::default(),
        intro_scroll: 0.0,
        intro_h: Default::default(),
        conv_at: Default::default(),
        list_scroll: Default::default(),
        briefing: HashSet::new(),
        failed_briefs: HashSet::new(),
        tx: None,
        rx: None,
        waker: None,
    };
    s.load_briefs();
    s.reload_groups();
    s.pod_selected = s.pod().first().map_or(0, |i| i.pr.number);
    // A first run has no repo to sync yet.
    if baton_core::repo().is_empty() {
        s.open_settings(4);
    }
    s
}

/// Headless renders (`--snap`, `--tree`) show the saved snapshot and start no work.
fn headless() -> bool {
    std::env::args().any(|a| a == "--snap" || a == "--tree" || a == "--script")
}

fn setup(s: &mut State, waker: Waker) {
    if headless() {
        return;
    }
    let (tx, rx) = channel();
    s.tx = Some(tx.clone());
    s.rx = Some(rx);
    s.waker = Some(waker.clone());
    s.image_cache = Some(ImageCache::new(waker.clone()));
    s.sync_now();
    std::thread::spawn(move || {
        loop {
            // A sync costs about 100 of GitHub's 5,000 GraphQL points an hour, so every five
            // minutes leaves room for ⌘R, sends and other tools on the same account.
            std::thread::sleep(std::time::Duration::from_secs(300));
            let _ = tx.send(Msg::Synced(Err(String::from("tick"))));
            waker();
        }
    });
}

fn poll(s: &mut State, _: f64, tx: &mut Tx) -> bool {
    // A playing video moves its clock and seek bar a few times a second.
    let playing = s.screen == Screen::Pr && s.videos.values().flatten().any(|p| p.is_playing() || p.is_seeking());
    if playing {
        tx.wake_after(std::time::Duration::from_millis(250));
    }
    let msgs: Vec<Msg> = s.rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
    if msgs.is_empty() {
        return playing;
    }
    for m in msgs {
        match m {
            Msg::Synced(Err(e)) if e == "tick" => {
                s.save_draft();
                s.sync_now()
            }
            // A sync that read GitHub before your last send landed is old: drop it and read again.
            Msg::Synced(Ok(_)) if !s.sync.land(None) => s.sync_now(),
            Msg::Synced(Ok(snap)) => {
                // A sync lists only tracked open PRs. Ones you opened from a link stay, and so
                // does the open page's, merged or closed, until you leave it.
                let page = if s.screen == Screen::Pr { s.diff_for } else { 0 };
                let kept: Vec<Item> = s.snap.items.iter().filter(|i| snap.get(i.pr.number).is_none() && ((s.fetched.contains(&i.pr.number) && i.pr.is_open()) || i.pr.number == page)).cloned().collect();
                // The open page's PR left the sync: it merged or closed. Read its state.
                if let Some(i) = kept.iter().find(|i| i.pr.number == page && i.pr.is_open()) {
                    let p = i.pr.clone();
                    s.spawn(move || Msg::Refreshed(baton_core::refresh(&p)));
                }
                s.snap = snap;
                s.snap.items.extend(kept);
                s.load_briefs();
                s.catch_up();
                if s.screen == Screen::Pr {
                    if let Some(i) = s.item(s.diff_for) {
                        if baton_core::db::has_diff(&i.pr) {
                            let fresh = pr::diff_state(i);
                            if fresh.files().len() != s.diff.files().len() {
                                s.diff = fresh;
                                s.refresh_notes();
                            }
                        }
                    }
                }
            }
            Msg::Synced(Err(e)) => {
                match s.sync.land(Some(&e)) {
                    true => s.notice = format!("Sync failed: {e}"),
                    false => s.sync_now(),
                }
            }
            Msg::Answer(n, idx, r) => {
                if let Some(t) = s.ask.as_mut().filter(|c| c.pr == n).and_then(|c| c.turns.get_mut(idx)) {
                    t.a = Some(r);
                }
            }
            Msg::Brief(n, r) => {
                s.briefing.remove(&n);
                match r {
                    Ok(b) => {
                        s.briefs.insert(n, b);
                        if s.screen == Screen::Pr && s.diff_for == n {
                            s.refresh_notes();
                        }
                    }
                    Err(e) => {
                        s.failed_briefs.insert(n);
                        s.notice = format!("Brief for #{n} failed: {e}");
                    }
                }
            }
            Msg::Detail(n, checks, comments, conversation) => {
                if s.diff_for == n {
                    s.detail = Some(Detail { pr: n, checks, comments, conversation });
                    s.refresh_notes();
                }
            }
            Msg::Video(url, path) => {
                s.fetching.remove(&url);
                let player = path.map(rune::Player::file);
                if let (Some(p), Some(w)) = (&player, &s.waker) {
                    // Wakes poll when the video loads or ends, so the controls catch up.
                    p.set_waker(w.clone());
                    p.set_muted(false);
                }
                s.videos.insert(url, player);
            }
            Msg::Image(url, bytes) => {
                s.fetching.remove(&url);
                if let (false, Some(cache)) = (bytes.is_empty(), &s.image_cache) {
                    let img = cache.load(bytes);
                    s.images.insert(url, img);
                }
            }
            Msg::Teams(t) => s.teams = t,
            Msg::TeamMembers(m) => {
                s.notice = format!("Added {} people", m.len());
                s.add_members(m);
            }
            Msg::Refreshed(Ok(now)) => {
                let n = now.number;
                let moved = s.item(n).is_some_and(|i| i.pr.head_sha != now.head_sha);
                if let Some(i) = s.snap.items.iter_mut().find(|i| i.pr.number == n) {
                    if let Some(end) = now.ended() {
                        i.why = format!("{end} into {}", now.base);
                        if end == "Closed" {
                            i.why = "Closed without merging".into();
                        }
                        i.action = None;
                    }
                    i.pr = now;
                }
                if moved && s.screen == Screen::Pr && s.diff_for == n {
                    if let Some(i) = s.item(n) {
                        s.diff = pr::diff_state(i);
                    }
                    s.refresh_notes();
                }
            }
            Msg::Refreshed(Err(_)) => {}
            Msg::Fetched(n, r) => s.fetched_pr(n, r),
            Msg::CatchUp(id, c) => {
                s.fetching.remove(&format!("thread:{id}"));
                if let Some(c) = c {
                    s.catch_ups.insert(id, c);
                }
            }
            Msg::Sent(pr, kind, target, r) => {
                // An answer for a send not in flight (a repeat) changes nothing.
                if s.sends.finish(pr, r.clone()).is_none() {
                    continue;
                }
                let took = r.as_deref().is_ok_and(|m| m != baton_core::demo::NOT_SENT);
                // The thread shows its new state now; the reload below confirms it.
                if let (true, DraftKind::Resolve(now), Some(d)) = (took, kind, s.detail.as_mut().filter(|d| d.pr == pr)) {
                    for c in d.comments.iter_mut().filter(|c| c.id == target || c.reply_to == target) {
                        c.resolved = now;
                    }
                    s.refresh_notes();
                }
                // A description that didn't save goes back to GitHub's.
                if took || (kind == DraftKind::Body && r.is_err()) {
                    let me = s.snap.viewer.clone();
                    if let Some(i) = s.snap.items.iter_mut().find(|i| i.pr.number == pr) {
                        // GitHub took it: show the result now, then read the PR back to confirm.
                        match kind {
                            DraftKind::Approve => baton_core::reviewed(i, &me, "APPROVED"),
                            DraftKind::RequestChanges => baton_core::reviewed(i, &me, "CHANGES_REQUESTED"),
                            DraftKind::Squash | DraftKind::Rebase => {
                                i.pr.end(baton_core::PrState::Merged);
                                (i.why, i.action) = (format!("Merged into {}", i.pr.base), None);
                            }
                            DraftKind::Close => {
                                i.pr.end(baton_core::PrState::Closed);
                                (i.why, i.action) = ("Closed without merging".into(), None);
                            }
                            DraftKind::AutoSquash => i.pr.auto_merge = true,
                            _ => {}
                        }
                        let p = i.pr.clone();
                        s.spawn(move || Msg::Refreshed(baton_core::refresh(&p)));
                    }
                }
                // The thread took your message: show it as your last one and its new state.
                s.catch_up();
                s.notice = r.clone().unwrap_or_else(|e| format!("Not sent: {e}"));
                if s.screen == Screen::Pr && s.diff_for == pr {
                    s.reload_detail();
                }
                // A merged or closed PR leaves the lists, but its open page keeps it until you leave.
                s.drop_ended();
                s.sync_now();
            }
        }
    }
    s.schedule_briefs();
    true
}

// ---------- shared bits ----------

pub fn ball_color(b: Ball, k: &Kit) -> Color {
    match b {
        Ball::You => k.c.warning.icon,
        Ball::Reviewer => k.c.info.icon,
        Ball::Agent => oklch(0.68, 0.16, 300.0),
        Ball::Ci => k.c.text_muted,
        Ball::Ready => k.c.success.icon,
        Ball::Below | Ball::Draft => k.c.text_faint,
    }
}

pub fn pod_color() -> Color {
    oklch(0.72, 0.11, 175.0)
}

pub fn dot(c: Color) -> El {
    el().size(8.0, 8.0).radius(4.0).fill(c)
}

pub fn small(t: impl Into<String>, k: &Kit, c: Color) -> El {
    text(t.into()).font(k.ty.small).color(c)
}

/// A PR as ⌘C copies it, as HTML and plain text: "#123 GitHub Graphite Baton +507/-3 — Title",
/// each name a link. `lead` goes first, such as "2. " in a stack.
fn pr_line(i: &Item, lead: &str) -> (String, String) {
    let (num, title, url) = (i.pr.number, &i.pr.title, &i.pr.url);
    // https://github.com/orbit-hq/orbit/pull/36871 → https://app.graphite.com/github/pr/orbit-hq/orbit/36871
    let graphite = url.replacen("https://github.com/", "https://app.graphite.com/github/pr/", 1).replacen("/pull/", "/", 1);
    let size = format!("+{}/-{}", i.pr.additions, i.pr.deletions);
    let esc = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let baton = format!("baton://pr/{num}");
    let html = format!("{lead}#{num} <a href=\"{}\">GitHub</a> <a href=\"{}\">Graphite</a> <a href=\"{baton}\">Baton</a> {size} — {}", esc(url), esc(&graphite), esc(title));
    (html, format!("{lead}#{num} GitHub {url} Graphite {graphite} Baton {baton} {size} — {title}"))
}

/// A PR number from "37509", "#37509", a GitHub or Graphite PR link, or `baton://pr/37509`.
pub fn pr_number(t: &str) -> Option<u32> {
    let t = t.trim().trim_start_matches('#');
    if let Ok(n) = t.parse() {
        return Some(n);
    }
    // GitHub: …/pull/36871/files. Graphite: …/github/pr/orbit-hq/orbit/36871/a-title-slug.
    let after = t.split("/pull/").nth(1)
        .or_else(|| t.split("baton://pr/").nth(1))
        .or_else(|| t.split("/github/pr/").nth(1).and_then(|r| r.splitn(3, '/').nth(2)))?;
    after.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn pr_numbers_from_every_kind_of_link() {
        for (t, n) in [
            ("37509", Some(37509)),
            ("#37509", Some(37509)),
            ("baton://pr/37509", Some(37509)),
            ("https://github.com/orbit-hq/orbit/pull/36871/files#diff-1", Some(36871)),
            ("https://app.graphite.com/github/pr/orbit-hq/orbit/36871/billing-2-4", Some(36871)),
            ("https://app.graphite.dev/github/pr/orbit-hq/orbit/36871", Some(36871)),
            ("https://github.com/orbit-hq/orbit/issues/12", None),
            ("admin history", None),
        ] {
            assert_eq!(super::pr_number(t), n, "{t}");
        }
    }
}

/// Seconds since 1970 for a time like "2026-12-11T14:12:46.132Z".
pub fn unix(t: &str) -> Option<u64> {
    let n = |r: std::ops::Range<usize>| t.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 719_469;
    Some((days * 86_400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?) as u64)
}

pub fn ago(secs: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    match now.saturating_sub(secs) {
        d if d < 60 => format!("{d} s ago"),
        d if d < 3600 => format!("{} min ago", d / 60),
        d => format!("{} h ago", d / 3600),
    }
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    cx.zoom(s.zoom);
    // Where the traffic lights end, in the zoomed view's points: title rows start past it.
    let inset = cx.titlebar_inset();
    // Light and Dark decide here, so the colours follow the setting whatever the window reports.
    let dark = match s.scheme.as_str() {
        "dark" => true,
        "light" => false,
        _ => cx.system_dark(),
    };
    let k = theme::kit(&s.theme, dark, s.text_size);
    let mut layer = Vec::new();
    let page = match s.screen {
        Screen::Home => row().grow(1.0).h_full().min_w(0.0).child(home::main(s, &k)).child(home::inspector(s, &k)),
        Screen::Pod => pod::view(s, &k),
        Screen::Settings => settings::view(s, &k, &mut layer),
        Screen::Pr => pr::view(s, &k, inset),
    };
    let base = match s.screen {
        Screen::Pr => row().w_full().h_full().fill(k.c.bg_base).child(page),
        _ => row().w_full().h_full().fill(k.c.bg_base).child(home::sidebar(s, &k, inset)).child(page),
    };
    if s.peek && matches!(s.screen, Screen::Home | Screen::Pod) {
        let win = cx.window_size();
        overlays::peek(s, &k, [win.0, win.1], &mut layer);
    }
    if s.media.is_some() && s.screen == Screen::Pr {
        let win = cx.window_size();
        pr::media_viewer(s, &k, [win.0, win.1], &mut layer);
    }
    if s.help {
        overlays::help(s, &k, &mut layer);
    }
    if s.palette.is_some() {
        overlays::palette(s, &k, &mut layer);
    }
    root(rune_kit::root(base, layer))
}

/// The mouse's back and forward buttons walk the history, on every screen.
fn root(page: El) -> El {
    page.on_button(|s: &mut State, b, _| match b {
        PointerButton::Back => {
            s.go_back();
            true
        }
        PointerButton::Forward => {
            s.go_forward();
            true
        }
        _ => false,
    })
}

/// ⌘Enter sends the open draft and Esc drops it, even while its text has focus.
fn on_key_capture(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    // The media viewer takes Esc to close and Space to play or pause its video.
    if let Some(url) = s.media.clone() {
        match &ev.key {
            Key::Escape => s.media = None,
            Key::Text(t) if t == " " => {
                if let Some(Some(p)) = s.videos.get(&url) {
                    if p.is_playing() { p.pause() } else { p.play() }
                }
            }
            _ => return false,
        }
        return true;
    }
    if !ev.mods.cmd {
        s.cmd_held = false;
    }
    if s.palette.is_some() && !ev.mods.cmd {
        let n = s.palette_hits().len().max(1);
        let Some((_, pick)) = s.palette.as_mut() else { return false };
        match ev.key {
            Key::Escape => s.palette = None,
            Key::Down => *pick = (*pick + 1) % n,
            Key::Up => *pick = (*pick + n - 1) % n,
            Key::Enter => s.palette_open(),
            _ => return false,
        }
        return true;
    }
    if !tx.text_focused() && !ev.mods.cmd && s.draft.is_none() {
        let t = if let Key::Text(t) = &ev.key { t.as_str() } else { "" };
        if t == "?" || (s.help && matches!(ev.key, Key::Escape)) {
            s.help = !s.help;
            return true;
        }
        let lists = matches!(s.screen, Screen::Home | Screen::Pod);
        if lists && (t == " " || (s.peek && matches!(ev.key, Key::Escape))) {
            s.peek = !s.peek;
            return true;
        }
        // J / K and Enter carry on to the list below, so the peek follows the selection.
        if s.peek && matches!(ev.key, Key::Enter) {
            s.peek = false;
        }
    }
    if matches!(ev.key, Key::BrowserBack) {
        s.go_back();
        return true;
    }
    if matches!(ev.key, Key::BrowserForward) {
        s.go_forward();
        return true;
    }
    // ⌘⇧C copies the whole stack of the PR ⌘C would copy.
    if ev.mods.cmd && ev.mods.shift && !ev.mods.alt && !tx.text_focused() {
        let c = match &ev.key {
            Key::Command(c) => Some(c.to_ascii_lowercase()),
            Key::Text(t) => t.chars().next().map(|c| c.to_ascii_lowercase()),
            _ => None,
        };
        if c == Some('c') {
            let num = match s.screen {
                Screen::Pr => s.diff_for,
                Screen::Pod if s.hovered == 0 => s.pod_selected,
                _ if s.hovered == 0 => s.selected,
                _ => s.hovered,
            };
            if num != 0 {
                s.copy_stack(num, tx);
                return true;
            }
        }
    }
    if ev.mods.cmd && !ev.mods.shift && !ev.mods.alt {
        // ⌘ chords arrive as `Key::Command`; keep `Text` for layouts that send it.
        let c = match &ev.key {
            Key::Command(c) => Some(c.to_ascii_lowercase()),
            Key::Text(t) => t.chars().next().map(|c| c.to_ascii_lowercase()),
            _ => None,
        };
        if let Some(c) = c {
            s.cmd_held = false;
            if c == ',' {
                s.open_settings(s.settings_tab);
                return true;
            }
            if c == 'k' {
                let mut edit = TextEdit::new(String::new());
                edit.focused = true;
                s.palette = if s.palette.is_some() { None } else { Some((edit, 0)) };
                s.peek = false;
                return true;
            }
            if c == 'l' && s.screen == Screen::Pr {
                s.open_ask();
                return true;
            }
            // ⌘C copies the PR under the mouse, else the selected one. In a PR with lines
            // picked, it copies the lines instead.
            if c == 'c' && !tx.text_focused() && (s.screen != Screen::Pr || s.line_sel.is_none()) {
                let num = match s.screen {
                    Screen::Pr => s.diff_for,
                    Screen::Pod if s.hovered == 0 => s.pod_selected,
                    _ if s.hovered == 0 => s.selected,
                    _ => s.hovered,
                };
                if num != 0 {
                    s.copy_pr(num, tx);
                    return true;
                }
            }
            if let Some((_, _, view)) = home::section_views(s).into_iter().find(|v| v.0 == Some(c)) {
                s.go(Screen::Pod, view);
                return true;
            }
            if let Some((_, _, screen, view)) = home::fixed_views().into_iter().find(|v| v.0 == c) {
                s.go(screen, view);
                return true;
            }
            if let Some((_, name)) = home::workstream_keys(s).into_iter().find(|w| w.0 == c) {
                s.go(Screen::Home, View::Workstream(name));
                return true;
            }
        }
    }
    if s.ask.is_some() && s.screen == Screen::Pr && s.draft.is_none() && matches!(ev.key, Key::Escape) {
        s.ask = None;
        return true;
    }
    if s.draft.is_some() {
        if matches!(ev.key, Key::Enter) && ev.mods.cmd {
            s.send_draft();
            return true;
        }
        if matches!(ev.key, Key::Escape) {
            s.discard_draft();
            return true;
        }
    }
    if ev.is_command('r') {
        s.sync_now();
        return true;
    }
    const STEPS: [f32; 9] = [0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75];
    if ev.is_command('=') || ev.is_command('+') {
        s.zoom = STEPS.iter().copied().find(|z| *z > s.zoom + 0.001).unwrap_or(s.zoom);
        return true;
    }
    if ev.is_command('-') {
        s.zoom = STEPS.iter().rev().copied().find(|z| *z < s.zoom - 0.001).unwrap_or(s.zoom);
        return true;
    }
    if ev.is_command('0') {
        s.zoom = 1.0;
        return true;
    }
    false
}

/// `baton://pr/37509`, from a link in Slack or anywhere else: opens that PR.
fn on_open_url(s: &mut State, url: &str, _: &mut Tx) {
    if let Some(n) = url.starts_with("baton://").then(|| pr_number(url)).flatten() {
        s.find_pr(n);
    }
}

fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    // Modifier presses reach only `on_key`: holding ⌘ shows the sidebar's shortcuts.
    if let Key::Modifier { modifier: Modifier::SuperLeft | Modifier::SuperRight, pressed } = ev.key {
        s.cmd_held = pressed;
        return true;
    }
    if s.screen == Screen::Settings {
        if matches!(ev.key, Key::Escape) {
            s.go_back();
            return true;
        }
        return false;
    }
    if s.screen == Screen::Pr {
        if matches!(ev.key, Key::Escape) {
            s.go_back();
            return true;
        }
        if let Key::Text(t) = &ev.key {
            match t.as_str() {
                // j leaves the description for the first hunk; k on the first hunk comes back.
                // j slides the description away for the first hunk; k on the first hunk brings it back.
                "j" if s.show_desc => s.show_desc = false,
                "k" if s.show_desc => s.intro_scroll = 0.0,
                "k" if !s.diff.key(ev, tx) => s.show_intro(),
                "a" => s.set_verdict(DraftKind::Approve),
                "m" => {
                    let n = s.diff_for;
                    let now = s.item(n).is_some_and(|i| states::merge(&i.pr) == states::Merge::Now);
                    s.start_draft(n, if now { DraftKind::Squash } else { DraftKind::AutoSquash });
                }
                "n" => s.set_verdict(DraftKind::RequestChanges),
                "r" => s.set_verdict(DraftKind::Review),
                "c" => match s.line_sel {
                    Some(r) => s.start_comment(r),
                    None => return false,
                },
                "i" if s.show_desc => s.show_desc = false,
                "i" => s.show_intro(),
                "C" => s.toggle_comments(false),
                "B" => s.toggle_comments(true),
                "t" => s.tree_view = !s.tree_view,
                "1" | "2" | "3" => s.jump_to_look(t.parse::<usize>().unwrap_or(1) - 1, tx),
                "w" => {
                    let wrap = !s.diff.wrap();
                    s.diff.set_wrap(wrap);
                    baton_core::db::set_setting("wrap", if wrap { "wrap" } else { "scroll" });
                }
                _ => return s.diff.key(ev, tx),
            }
            return true;
        }
        return s.diff.key(ev, tx);
    }
    let list: Vec<u32> = match s.screen {
        Screen::Pod => s.pod().iter().map(|i| i.pr.number).collect(),
        _ => home::visible(s),
    };
    let cur = if s.screen == Screen::Pod { s.pod_selected } else { s.selected };
    let step = match &ev.key {
        Key::Text(t) if t == "j" => 1i32,
        Key::Text(t) if t == "k" => -1,
        Key::Enter => {
            s.open_pr(cur);
            return true;
        }
        Key::Text(t) if t == "d" && s.screen == Screen::Home => {
            s.start_draft(cur, DraftKind::Action);
            return true;
        }
        Key::Text(t) if t == "m" && s.screen == Screen::Home => {
            let View::Workstream(name) = &s.view else { return false };
            let Some(first) = home::lane_items(s, name, None).iter().find(|i| i.workstream.is_some()).map(|i| i.pr.number) else { return false };
            s.start_draft(first, DraftKind::Thread);
            return true;
        }
        _ => return false,
    };
    if list.is_empty() {
        return false;
    }
    let next = match list.iter().position(|n| *n == cur) {
        Some(i) => (i as i32 + step).rem_euclid(list.len() as i32) as usize,
        None => 0,
    };
    if s.screen == Screen::Pod {
        s.pod_selected = list[next];
    } else {
        s.selected = list[next];
    }
    tx.scroll_into_view(format!("pr-{}", list[next]));
    true
}

fn main() {
    rune::prewarm_gpu();
    let font = setting("font", "inter-sf");
    let spec = AppSpec::<State> {
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        scenes: &[
            ("pod", |s| {
                if let Some(id) = s.sections.first().map(|x| x.id.clone()) {
                    s.go(Screen::Pod, View::Section(id))
                }
            }),
            ("settings", |s| s.open_settings(0)),
            ("settings-briefs", |s| s.open_settings(1)),
            ("settings-sections", |s| s.open_settings(2)),
            ("nord", |s| s.theme = "nord".into()),
            ("light", |s| s.scheme = "light".into()),
            ("light-pr", |s| {
                s.scheme = "light".into();
                s.open_pr(1209);
                s.show_desc = false;
            }),
            ("settings-everything", |s| s.open_settings(3)),
            ("settings-repo", |s| s.open_settings(4)),
            ("pr-video", |s| {
                s.open_pr(1201);
                for url in pr::video_urls(&s.item(1201).map(|i| i.pr.body.clone()).unwrap_or_default()) {
                    let id = url.rsplit('/').next().unwrap_or_default().to_string();
                    let f = baton_core::home().join("media").join(format!("{id}.mp4"));
                    s.videos.insert(url, f.exists().then(|| rune::Player::file(f)));
                }
            }),
            ("pr-edit-body", |s| {
                s.open_pr(1201);
                s.start_draft(1201, DraftKind::Body);
            }),
            ("workstream", |s| {
                // Reads the threads here, so the render shows real catch-ups.
                let name = "Flaky tests".to_string();
                s.go(Screen::Home, View::Workstream(name.clone()));
                let items = home::lane_items(s, &name, None);
                let ids: Vec<String> = items.iter().flat_map(|i| [i.workstream.clone(), i.thread.clone()]).flatten().map(|t| t.id).collect();
                for id in ids {
                    if let Some(c) = baton_core::threads::catch_up(&id) {
                        s.catch_ups.insert(id, c);
                    }
                }
            }),
            ("workstream-reply", |s| {
                let name = "Flaky tests".to_string();
                s.go(Screen::Home, View::Workstream(name.clone()));
                let items = home::lane_items(s, &name, None);
                let (ws, first) = (items.iter().find_map(|i| i.workstream.clone()), items[0].pr.number);
                if let Some(w) = ws {
                    if let Some(c) = baton_core::threads::catch_up(&w.id) {
                        s.catch_ups.insert(w.id, c);
                    }
                }
                s.start_draft(first, DraftKind::Thread);
            }),
            ("palette", |s| {
                let mut edit = TextEdit::new("billing".to_string());
                edit.focused = true;
                s.palette = Some((edit, 1));
            }),
            ("palette-number", |s| {
                s.palette = Some((TextEdit::new("1209".to_string()), 0));
            }),
            ("pr-outdated", |s| {
                if s.item(1198).is_none() {
                    if let Ok(i) = baton_core::fetch_pr(1198) {
                        s.fetched.insert(1198);
                        s.snap.items.push(i);
                    }
                }
                proto_detail(s, 1198);
            }),
            // After GitHub took your approval (`Msg::Sent`): the bar shows it in place of Approve.
            ("pr-approved", |s| {
                s.open_pr(1198);
                s.show_desc = false;
                let me = s.snap.viewer.clone();
                if let Some(i) = s.snap.items.iter_mut().find(|i| i.pr.number == 1198) {
                    baton_core::reviewed(i, &me, "APPROVED");
                }
            }),
            ("pr-merge", |s| {
                s.open_pr(1216);
                s.show_desc = false;
                s.start_draft(1216, DraftKind::Squash);
            }),
            ("pr-env", |s| {
                // A real PR by number ($BATON_PR) with its comments loaded, Comments tab open.
                let n: u32 = std::env::var("BATON_PR").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
                if s.item(n).is_none() {
                    if let Ok(i) = baton_core::fetch_pr(n) {
                        s.fetched.insert(n);
                        s.snap.items.push(i);
                    }
                }
                proto_detail(s, n);
                s.side_tab = 1;
            }),
            ("pr-image", |s| {
                // A description with a screenshot in it, decoded from the README's own media.
                let url = "https://example.com/everything.png".to_string();
                let cache = ImageCache::new(std::sync::Arc::new(|| {}));
                if let Ok(bytes) = std::fs::read("docs/media/everything.png") {
                    // Headless has no waker to rebuild once the decoder finishes, so wait for it here.
                    let img = cache.load(bytes);
                    let _ = img.wait();
                    s.images.insert(url.clone(), img);
                }
                s.image_cache = Some(cache);
                if let Some(i) = s.snap.items.iter_mut().find(|i| i.pr.number == 1204) {
                    i.pr.body = format!("The Billing page now shows usage.\n\n![The Billing page]({url})\n\nThat's all.\n");
                }
                s.open_pr(1204);
                match std::env::var("BATON_MEDIA").ok().as_deref() {
                    // A local video file plays in the viewer.
                    Some(path) if path.ends_with(".mp4") => {
                        let v = "https://example.com/clip.mp4".to_string();
                        s.videos.insert(v.clone(), Some(rune::Player::file(std::path::PathBuf::from(path))));
                        s.media = Some(v);
                    }
                    Some(_) => s.media = Some(url),
                    None => {}
                }
            }),
            // $BATON_PR with bots shown and a reply open under comment $BATON_REPLY.
            ("pr-reply", |s| {
                let n: u32 = std::env::var("BATON_PR").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
                if s.item(n).is_none() {
                    if let Ok(i) = baton_core::fetch_pr(n) {
                        s.fetched.insert(n);
                        s.snap.items.push(i);
                    }
                }
                proto_detail(s, n);
                s.side_tab = 1;
                s.show_bots = true;
                s.show_desc = false;
                if let Some(id) = std::env::var("BATON_REPLY").ok().and_then(|v| v.parse().ok()) {
                    s.start_reply(id);
                    if let Some(d) = s.draft.as_mut() {
                        d.edit = rune::TextEdit::new(String::from("Good catch, fixed in the next push."));
                    }
                }
                s.refresh_notes();
            }),
            // A link to $BATON_PR that Baton doesn't track: the page opens at once and fills in.
            ("pr-open", |s| {
                let n: u32 = std::env::var("BATON_PR").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
                s.find_pr(n);
                // Headless runs no background work: with $BATON_FETCH, read it here as the app would.
                if std::env::var("BATON_FETCH").is_ok() {
                    let t = std::time::Instant::now();
                    let r = baton_core::fetch_pr(n);
                    eprintln!("fetch_pr #{n}: {:.2}s", t.elapsed().as_secs_f32());
                    s.fetched_pr(n, r);
                }
            }),
            ("pr-comments", |s| {
                proto_detail(s, 1198);
                s.side_tab = 1;
            }),
            ("pr-merged", |s| {
                s.open_pr(1216);
                if let Some(i) = s.snap.items.iter_mut().find(|i| i.pr.number == 1216) {
                    i.pr.end(baton_core::PrState::Merged);
                    i.why = "Merged into main".into();
                }
            }),
            ("pr-close", |s| {
                let n = s.snap.items.iter().find(|i| i.kind == Kind::Mine).map_or(0, |i| i.pr.number);
                s.open_pr(n);
                s.start_draft(n, DraftKind::Close);
            }),
            ("pr-note", |s| {
                proto_detail(s, 1198);
                s.start_draft(1198, DraftKind::Note);
            }),
            ("pr-detail", |s| {
                s.open_pr(1198);
                if let Some(pr) = s.item(1198).map(|i| i.pr.clone()) {
                    s.detail = Some(Detail { pr: 1198, checks: baton_core::detail::checks(&pr).unwrap_or_default(), comments: baton_core::detail::comments(&pr).unwrap_or_default(), conversation: baton_core::detail::conversation(&pr).unwrap_or_default() });
                    s.refresh_notes();
                }
            }),
            ("merge", |s| {
                let n = s.selected;
                if let Some(i) = s.snap.items.iter_mut().find(|i| i.pr.number == n) {
                    i.action = Some(Action::Merge);
                }
                s.start_draft(n, DraftKind::Action);
            }),
            ("sending", |s| {
                let _ = s.sends.start(1215, DraftKind::Thread, "Sending to Flaky tests…".into());
                let _ = s.sends.start(1202, DraftKind::Thread, String::new());
                s.sends.finish(1202, Ok("Sent to Usage-based billing".into()));
            }),
            ("send-failed", |s| {
                let _ = s.sends.start(1215, DraftKind::Thread, String::new());
                s.sends.finish(1215, Err("amp: This thread is archived and cannot be continued.".into()));
            }),
            ("everything-hidden", |s| {
                if let Some(g) = s.groups.iter_mut().find(|g| g.rule == baton_core::sections::Rule::ReviewRequests) {
                    g.hidden = true;
                }
            }),
            ("settings-open", |s| {
                s.open_settings(1);
                s.open_select = Some("model".into());
            }),
            ("opencode", |s| s.theme = "opencode".into()),
            ("pr", |s| {
                let n = s.pod_selected;
                s.open_pr(n)
            }),
            ("ask", |s| {
                if let Some(n) = s.briefs.keys().min().copied() {
                    s.open_pr(n);
                    s.show_desc = false;
                    s.open_ask();
                    let path = s.diff.files().first().map(|f| f.path().to_string()).unwrap_or_default();
                    if let Some(c) = s.ask.as_mut() {
                        c.edit.focused = false;
                        c.turns.push(Turn { scope: c.scope.clone(), q: "What calls this, and what breaks if it returns nil?".into(), a: Some(Ok(format!("Two callers use it: `{path}:12` builds the list and `{path}:40` renders it.\n\n- A nil would crash the render at `{path}:44`, since it passes the rows straight into `.map()`.\n- The list builder already guards it (inference: the guard looks deliberate)."))) });
                        c.turns.push(Turn { scope: Scope::Pr, q: "Is anything here covered by tests?".into(), a: None });
                    }
                }
            }),
            ("pr-brief", |s| {
                if let Some(n) = s.briefs.keys().next().copied() {
                    s.open_pr(n)
                }
            }),
            ("zoomed", |s| s.zoom = 1.25),
            ("cmd", |s| s.cmd_held = true),
            ("pr-open", |s| s.open_pr(1209)),
            ("pr-comment", |s| {
                s.open_pr(1209);
                let r = LineRange { file: 0, start: rune_kit::diff::LineRef::new(rune_kit::diff::Side::New, 3), end: rune_kit::diff::LineRef::new(rune_kit::diff::Side::New, 5) };
                s.line_sel = Some(r);
                s.start_comment(r);
            }),
            ("pr-review", |s| {
                s.open_pr(1211);
                s.show_desc = false;
                s.set_verdict(DraftKind::Approve);
            }),
            ("agents", |s| s.go(Screen::Home, View::Ball(Ball::Agent))),
            ("pr-full", |s| {
                s.open_pr(1209);
                if let Some(pr) = s.item(1209).map(|i| i.pr.clone()) {
                    s.detail = Some(Detail { pr: 1209, checks: baton_core::detail::checks(&pr).unwrap_or_default(), comments: baton_core::detail::comments(&pr).unwrap_or_default(), conversation: baton_core::detail::conversation(&pr).unwrap_or_default() });
                    s.refresh_notes();
                }
            }),
            ("pr-desc", |s| {
                s.open_pr(1209);
                s.show_desc = true;
                s.tree_view = false;
            }),
            ("inspect-brief", |s| {
                if let Some(n) = s.briefs.iter().max_by_key(|(_, b)| b.looks.len()).map(|(n, _)| *n) {
                    s.go(Screen::Home, View::Everything);
                    s.selected = n;
                }
            }),
            ("reviewers", |s| s.go(Screen::Home, View::Ball(Ball::Reviewer))),
            ("workstream", |s| {
                if let Some((name, ..)) = home::workstreams(s).into_iter().next() {
                    s.go(Screen::Home, View::Workstream(name))
                }
            }),
            ("draft", |s| {
                let n = s.selected;
                s.start_draft(n, DraftKind::Action)
            }),
        ],
        fonts: rune_theme_opencode::FONTS,
        families: theme::families(&font),
        ..AppSpec::new("Baton", (1440.0, 900.0), init, view)
    };
    App::new(spec).on_open_url(on_open_url).on_key_capture(on_key_capture).modifier_keys().color_scheme(scheme(&setting("scheme", "system"))).run();
}

#[allow(dead_code)]
fn unused(_: &Item) {}

/// Opens a PR with its comments and conversation loaded, for snapshots.
fn proto_detail(s: &mut State, n: u32) {
    s.open_pr(n);
    if let Some(pr) = s.item(n).map(|i| i.pr.clone()) {
        s.detail = Some(Detail { pr: n, checks: baton_core::detail::checks(&pr).unwrap_or_default(), comments: baton_core::detail::comments(&pr).unwrap_or_default(), conversation: baton_core::detail::conversation(&pr).unwrap_or_default() });
        s.refresh_notes();
    }
}

