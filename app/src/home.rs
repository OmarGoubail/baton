//! The home screen: the sidebar, the list for the current view, and the inspector.

use baton_core::{Ball, Brief, Item, Kind};
use rune::{Color, El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Kit, Markdown, SegmentedControl, Spinner, TextArea};

use crate::states::{SendState, SyncState};
use crate::{DraftKind, Screen, State, View, ago, ball_color, dot, pod_color, small};

/// Letters ⌘ jumps to workstreams with. Skips the ones macOS and Baton already use
/// (⌘A ⌘C ⌘V ⌘X ⌘Z ⌘Q ⌘W ⌘H ⌘M ⌘R ⌘K ⌘L ⌘F).
const LETTERS: &str = "sdgetyuiopbnj";

/// Your PRs' workstreams, in the order of their first PR: name, PRs, PRs waiting on you, agent running.
pub fn workstreams(s: &State) -> Vec<(String, usize, usize, bool)> {
    let mut out: Vec<(String, usize, usize, bool)> = Vec::new();
    for i in s.snap.items.iter().filter(|i| i.kind == Kind::Mine) {
        let name = i.workstream.as_ref().map_or("Unlinked".to_string(), |w| w.title.clone());
        let running = i.thread.as_ref().is_some_and(|t| t.running());
        match out.iter_mut().find(|w| w.0 == name) {
            Some(w) => {
                w.1 += 1;
                w.2 += (i.ball == Ball::You) as usize;
                w.3 |= running;
            }
            None => out.push((name, 1, (i.ball == Ball::You) as usize, running)),
        }
    }
    out
}

/// A ⌘ letter for each workstream: an initial of its title when free, else the next free letter.
pub fn workstream_keys(s: &State) -> Vec<(char, String)> {
    let mut used: Vec<char> = Vec::new();
    let mut out = Vec::new();
    for (name, ..) in workstreams(s) {
        let initials: Vec<char> = name.split_whitespace().filter_map(|w| w.chars().next()).map(|c| c.to_ascii_lowercase()).collect();
        if let Some(c) = initials.into_iter().chain(LETTERS.chars()).find(|c| LETTERS.contains(*c) && !used.contains(c)) {
            used.push(c);
            out.push((c, name));
        }
    }
    out
}

/// The views of your PRs, ⌘1 to ⌘5.
pub fn fixed_views() -> Vec<(char, &'static str, Screen, View)> {
    vec![
        ('1', "Everything", Screen::Home, View::Everything),
        ('2', "Your move", Screen::Home, View::YourMove),
        ('3', "Waiting on reviewers", Screen::Home, View::Ball(Ball::Reviewer)),
        ('4', "Agents working", Screen::Home, View::Ball(Ball::Agent)),
        ('5', "Ready to merge", Screen::Home, View::Ball(Ball::Ready)),
    ]
}

/// Your sections, ⌘6 to ⌘9 for the first four: key, name, view.
pub fn section_views(s: &State) -> Vec<(Option<char>, String, View)> {
    s.sections.iter().enumerate().map(|(n, sec)| (char::from_digit(n as u32 + 6, 10).filter(|_| n < 4), sec.name.clone(), View::Section(sec.id.clone()))).collect()
}

/// Your PRs in one workstream, stacks bottom-up, optionally only those with one ball.
pub fn lane_items<'a>(s: &'a State, name: &str, only: Option<Ball>) -> Vec<&'a Item> {
    let mut prs: Vec<&Item> = s
        .snap
        .items
        .iter()
        .filter(|i| i.kind == Kind::Mine && i.workstream.as_ref().map_or("Unlinked", |w| w.title.as_str()) == name)
        .filter(|i| only.is_none_or(|b| i.shows_in(b)))
        .collect();
    prs.sort_by_key(|i| i.stack.as_ref().map_or((i.pr.number, 0), |st| (st.bottom, st.pos)));
    prs
}

/// A workstream's rows as the current view shows them. Everything leaves out the PRs its
/// Your move list already shows, so no PR appears twice.
fn lane_view<'a>(s: &'a State, name: &str) -> Vec<&'a Item> {
    match &s.view {
        View::Ball(b) => lane_items(s, name, Some(*b)),
        View::Everything => lane_items(s, name, None).into_iter().filter(|i| i.ball != Ball::You).collect(),
        _ => lane_items(s, name, None),
    }
}

/// Everything's groups as they show: each group's PRs, yours split by workstream.
pub fn everything_blocks(s: &State) -> Vec<(usize, Vec<(Option<String>, Vec<&Item>)>)> {
    let order: Vec<String> = workstreams(s).into_iter().map(|w| w.0).collect();
    s.everything()
        .into_iter()
        .map(|(gi, prs)| {
            if s.groups[gi].rule != baton_core::sections::Rule::Mine {
                // One block per person, in the order their first PR shows.
                let mut people: Vec<String> = Vec::new();
                for i in &prs {
                    if !people.contains(&i.pr.author) {
                        people.push(i.pr.author.clone());
                    }
                }
                return (gi, people.into_iter().map(|p| { let v = prs.iter().copied().filter(|i| i.pr.author == p).collect(); (Some(p), v) }).collect());
            }
            let name = |i: &Item| i.workstream.as_ref().map_or("Unlinked".to_string(), |w| w.title.clone());
            let blocks = order
                .iter()
                .map(|w| (Some(w.clone()), crate::everything::stack_order(prs.iter().copied().filter(|i| &name(i) == w).collect())))
                .filter(|(_, v)| !v.is_empty())
                .collect();
            (gi, blocks)
        })
        .collect()
}

/// The PRs J / K walk on the home screen, in the order they show.
pub fn visible(s: &State) -> Vec<u32> {
    let queue = || s.snap.your_move().into_iter();
    let lanes = || workstreams(s).into_iter().flat_map(|(n, ..)| lane_view(s, &n));
    let prs: Vec<&Item> = match &s.view {
        View::Everything => everything_blocks(s).into_iter().flat_map(|(_, b)| b.into_iter().flat_map(|(_, v)| v)).collect(),
        View::YourMove => queue().collect(),
        View::Ball(_) => lanes().collect(),
        View::Workstream(n) => lane_view(s, n),
        View::Section(_) => Vec::new(),
    };
    prs.iter().map(|i| i.pr.number).collect()
}

pub fn key_hint(t: impl Into<String>, k: &Kit) -> El {
    let c = &k.c;
    row().h(18.0).px(5.0).radius(4.0).center().fill(c.layer_03).border(1.0, c.border_weak).child(text(t.into()).font(k.ty.small_medium).color(c.text_muted))
}

fn eyebrow(t: &str, k: &Kit) -> El {
    text(t.to_uppercase()).font(k.ty.small_medium).color(k.c.text_faint)
}

#[allow(clippy::too_many_arguments)]
fn side_row(label: &str, count: usize, color: Option<Color>, on: bool, key: Option<char>, s: &State, k: &Kit, f: impl Fn(&mut State) + 'static) -> El {
    let c = &k.c;
    let trailing = match key {
        Some(key) if s.cmd_held => key_hint(format!("⌘{}", key.to_ascii_uppercase()), k),
        _ => small(if count > 0 { count.to_string() } else { String::new() }, k, c.text_faint),
    };
    row()
        .w_full()
        .h(30.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(k.radius.md)
        .fill(if on { c.layer_02 } else { Color::TRANSPARENT })
        .hover_fill(c.hover)
        .on_press(f)
        .child(match color {
            Some(col) => dot(col),
            None => el().size(8.0, 8.0),
        })
        .child(text(label.to_owned()).font(k.ty.ui).color(c.text_base).truncate().shrink().grow(1.0))
        .child(trailing)
}

fn sync_status(s: &State, k: &Kit) -> El {
    let c = &k.c;
    let (lead, label) = if s.sync.running() {
        (Spinner::new().size(12.0).build(k), "Syncing…".to_string())
    } else if let SyncState::Failed(_) = &s.sync {
        (dot(c.danger.icon), "Sync failed".to_string())
    } else if s.snap.synced_at == 0 {
        (dot(c.text_faint), "Not synced yet".to_string())
    } else {
        (dot(c.success.icon), format!("Synced {}", ago(s.snap.synced_at)))
    };
    col()
        .w_full()
        .gap(6.0)
        .pt(10.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], c.border_weak)
        .child(if s.notice.is_empty() { el() } else { text(s.notice.clone()).font(k.ty.small).color(c.text_muted).wrap().px(10.0) })
        .child(
            row().w_full().h(24.0).px(10.0).gap(8.0).center_y()
                .child(row().size(12.0, 12.0).center().child(lead))
                .child(small(label, k, c.text_muted).truncate().shrink().grow(1.0))
                .child(key_hint("⌘R", k)),
        )
}

pub fn sidebar(s: &State, k: &Kit, inset: f32) -> El {
    let c = &k.c;
    let mine = |b: Option<Ball>| s.snap.items.iter().filter(|i| i.kind == Kind::Mine && b.is_none_or(|b| i.shows_in(b))).count();
    let mut fixed = col().gap(2.0);
    for (key, label, screen, view) in fixed_views() {
        let (count, color) = match (&screen, &view) {
            (_, View::Everything) => (mine(None), None),
            (_, View::YourMove) => (s.snap.your_move().len(), Some(ball_color(Ball::You, k))),
            (_, View::Ball(b)) => (mine(Some(*b)), Some(ball_color(*b, k))),
            _ => (0, None),
        };
        let on = s.screen == screen && s.view == view;
        fixed = fixed.child(side_row(label, count, color, on, Some(key), s, k, move |s: &mut State| s.go(screen, view.clone())));
    }
    let mut secs = col().gap(2.0);
    for (key, name, view) in section_views(s) {
        let View::Section(id) = &view else { continue };
        let count = s.section_prs(id).len();
        let on = s.screen == Screen::Pod && s.view == view;
        secs = secs.child(side_row(&name, count, Some(pod_color()), on, key, s, k, move |s: &mut State| s.go(Screen::Pod, view.clone())));
    }
    if s.sections.is_empty() {
        secs = secs.child(small("No sections yet", k, c.text_faint).px(10.0));
    }
    let sections_head = row().w_full().pr(4.0).center_y()
        .child(eyebrow("Sections", k).px(10.0).grow(1.0))
        .child(Button::new("+").variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).on_press(|s: &mut State| s.new_section()).build(k));
    let keys = workstream_keys(s);
    let mut ws = col().gap(2.0);
    for (name, n, waiting, running) in workstreams(s) {
        let color = if running { Some(ball_color(Ball::Agent, k)) } else if waiting > 0 { Some(ball_color(Ball::You, k)) } else { None };
        let view = View::Workstream(name.clone());
        let on = s.screen == Screen::Home && s.view == view;
        let key = keys.iter().find(|(_, w)| *w == name).map(|(c, _)| *c);
        ws = ws.child(side_row(&name, n, color, on, key, s, k, move |s: &mut State| s.go(Screen::Home, view.clone())));
    }
    col()
        .w(260.0)
        .h_full()
        .padding(14.0)
        .pt(0.0)
        .gap(16.0)
        .fill(c.bg_deep)
        .border_sides([0.0, 1.0, 0.0, 0.0], c.border_weak)
        // The title row shares the traffic lights' band: it starts past them and drags the window.
        .child(
            row().w_full().h(30.0).mt(4.0).gap(8.0).center_y().pl((inset + 10.0 - 14.0).max(10.0)).window_drag()
                .child(text("Baton").font(k.ty.body_medium).color(c.text_strong))
                .child(small(baton_core::repo(), k, c.text_faint).truncate().shrink()),
        )
        .child(fixed)
        .child(col().w_full().gap(6.0).child(sections_head).child(secs))
        .child(eyebrow("Workstreams", k).px(10.0))
        .child(col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(ws))
        .child(side_row("Settings", 0, None, s.screen == Screen::Settings, Some(','), s, k, |s: &mut State| s.go(Screen::Settings, View::Everything)))
        .child(sync_status(s, k).mt(-12.0))
}

fn stack_tag(i: &Item, k: &Kit) -> El {
    match &i.stack {
        Some(st) => Badge::new(format!("{}/{}", st.pos, st.len)).variant(BadgeVariant::Subtle).mono().build(k),
        None => el(),
    }
}

fn queue_card(i: &Item, idx: usize, s: &State, k: &Kit) -> El {
    let c = &k.c;
    let num = i.pr.number;
    let on = s.selected == num;
    let context = match (&i.workstream, i.kind) {
        (Some(w), _) => w.title.clone(),
        (None, Kind::Mine) => "no thread linked".into(),
        _ => format!("+{} −{} · {} files", i.pr.additions, i.pr.deletions, i.pr.files),
    };
    let label = i.action.map_or("Open", |a| a.label());
    row()
        .key(format!("pr-{num}"))
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .center_y()
        .radius(k.radius.lg)
        .fill(if on { c.layer_02 } else { c.layer_01 })
        .border(1.0, if on { c.border_strong } else { c.border_weak })
        .hover_fill(c.layer_02)
        .on_press(move |s: &mut State| s.selected = num)
        .on_double_press(move |s: &mut State| s.open_pr(num))
        .on_hover_change(move |s: &mut State, inside: bool, _: &mut Tx| {
            if inside {
                s.hovered = num;
            } else if s.hovered == num {
                s.hovered = 0;
            }
        })
        .child(small(format!("{}", idx + 1), k, c.text_faint).w(18.0))
        .child(el().w(3.0).h(36.0).radius(2.0).fill(ball_color(Ball::You, k)))
        .child(
            col().grow(1.0).shrink().gap(3.0)
                .child(
                    row().gap(8.0).center_y()
                        .child(text(format!("#{num}")).font(k.ty.mono).color(c.text_muted))
                        .child(stack_tag(i, k))
                        .child(text(i.pr.title.clone()).font(k.ty.ui_medium).color(c.text_base).truncate().shrink()),
                )
                .child(
                    row().gap(6.0)
                        .child(text(i.why.clone()).font(k.ty.small_medium).color(ball_color(Ball::You, k)))
                        .child(small("·", k, c.text_faint))
                        .child(small(context, k, c.text_muted).truncate().shrink()),
                ),
        )
        .child(if s.sends.doing(num).is_some() {
            send_status(s, num, k)
        } else {
            Button::new(label)
                .variant(if on { ButtonVariant::Contrast } else { ButtonVariant::Neutral })
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut State| s.start_draft(num, DraftKind::Action))
                .build(k)
        })
}

fn lane_row(i: &Item, s: &State, k: &Kit) -> El {
    let c = &k.c;
    let num = i.pr.number;
    let indent = i.stack.as_ref().map_or(0.0, |st| (st.pos as f32 - 1.0).min(6.0) * 14.0);
    let muted = matches!(i.ball, Ball::Below | Ball::Draft);
    row()
        .key(format!("pr-{num}"))
        .w_full()
        .h(30.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(k.radius.md)
        .fill(if s.selected == num { c.layer_02 } else { Color::TRANSPARENT })
        .hover_fill(c.hover)
        .on_press(move |s: &mut State| s.selected = num)
        .on_double_press(move |s: &mut State| s.open_pr(num))
        .on_hover_change(move |s: &mut State, inside: bool, _: &mut Tx| {
            if inside {
                s.hovered = num;
            } else if s.hovered == num {
                s.hovered = 0;
            }
        })
        .child(el().w(indent))
        .child(text(if i.stack.as_ref().is_some_and(|st| st.pos > 1) { "└" } else { " " }).font(k.ty.mono).color(c.text_faint))
        .child(text(format!("#{num}")).font(k.ty.mono).color(c.text_muted))
        .child(text(i.pr.title.clone()).font(k.ty.ui).color(if muted { c.text_muted } else { c.text_base }).truncate().shrink().grow(1.0))
        .child(crate::everything::own_state(i, k))
        .child(small(i.why.clone(), k, c.text_faint).truncate().shrink())
        .child(row().w(86.0).gap(6.0).center_y().child(dot(ball_color(i.ball, k))).child(text(i.ball.label()).font(k.ty.small_medium).color(ball_color(i.ball, k))))
}

pub fn open_in_amp(prs: &[&Item], k: &Kit) -> El {
    match prs.iter().find_map(|i| i.workstream.as_ref().map(|w| w.url.clone())) {
        Some(u) => Button::new("Open in Amp").variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).on_press(move |_: &mut State| baton_core::act::open(&u)).build(k),
        None => el(),
    }
}

fn lane(name: &str, s: &State, k: &Kit) -> El {
    let c = &k.c;
    let prs = lane_view(s, name);
    if prs.is_empty() {
        return el();
    }
    let mut body = col().gap(1.0);
    for p in &prs {
        body = body.child(lane_row(p, s, k));
    }
    col()
        .w_full()
        .gap(6.0)
        .child(
            row().gap(8.0).center_y().px(10.0)
                .child(text(name.to_owned()).font(k.ty.ui_medium).color(c.text_strong))
                .child(open_in_amp(&prs, k))
                .child(el().grow(1.0))
                .child(small(format!("{} PRs", prs.len()), k, c.text_faint)),
        )
        .child(body)
}

/// What a ball view shows when none of your PRs is in it, and what would put one there.
fn empty_state(b: Ball, k: &Kit) -> El {
    let c = &k.c;
    let (title, why) = match b {
        Ball::Reviewer => ("Nothing waits on a reviewer", "PRs show here when they're green and need a human review."),
        Ball::Agent => ("No agent is working on your PRs", "PRs show here while their agent thread is running."),
        Ball::Ready => ("Nothing is ready to merge", "PRs show here once they're approved and their checks pass."),
        _ => ("Nothing here right now", ""),
    };
    col().w_full().py(48.0).gap(8.0).center().radius(k.radius.lg).border(1.0, c.border_weak)
        .child(row().size(28.0, 28.0).radius(14.0).center().fill(c.layer_02).child(dot(ball_color(b, k))))
        .child(text(title).font(k.ty.ui_medium).color(c.text_base))
        .child(small(why, k, c.text_faint))
}

fn heading(title: &str, badge: Option<El>, right: El, k: &Kit) -> El {
    row().gap(10.0).center_y()
        .child(text(title.to_owned()).font(k.ty.body_medium).color(k.c.text_strong))
        .child(badge.unwrap_or_else(el))
        .child(el().grow(1.0))
        .child(right)
}

pub fn main(s: &State, k: &Kit) -> El {
    let c = &k.c;
    let mut content = col().w_full().padding(28.0).gap(26.0);
    let hint = || small("J / K move · ↵ or double-click opens · D drafts the next action · ⌘↵ sends", k, c.text_faint);

    if s.view == View::YourMove {
        let queue = s.snap.your_move();
        let mut cards = col().gap(6.0);
        for (n, i) in queue.iter().enumerate() {
            cards = cards.child(queue_card(i, n, s, k));
        }
        if queue.is_empty() {
            cards = cards.child(small(if s.snap.synced_at == 0 { "Syncing your PRs for the first time…" } else { "Nothing waits on you." }, k, c.text_muted).px(10.0));
        }
        let badge = Badge::new(queue.len().to_string()).variant(BadgeVariant::Warning).build(k);
        content = content.child(col().gap(10.0).child(heading("Your move", Some(badge), hint(), k)).child(cards));
    }

    match &s.view {
        View::Everything => {
            let edit = Button::new("Edit groups").variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).on_press(|s: &mut State| s.open_settings(3)).build(k);
            content = content.child(heading("Everything", Some(edit), hint(), k));
            for (gi, blocks) in everything_blocks(s) {
                let g = &s.groups[gi];
                let n: usize = blocks.iter().map(|b| b.1.len()).sum();
                let yours = blocks.iter().flat_map(|b| &b.1).filter(|i| i.ball == Ball::You).count();
                let mut body = col().w_full().gap(10.0);
                for (sub, prs) in &blocks {
                    body = body.child(crate::everything::block(sub.as_deref(), prs, s, k));
                }
                if n == 0 {
                    body = body.child(small("Nothing here.", k, c.text_faint).px(10.0));
                }
                let count = if yours > 0 { Some(Badge::new(format!("{yours} your move")).variant(BadgeVariant::Warning).build(k)) } else { None };
                content = content.child(
                    col().w_full().gap(8.0)
                        .child(row().gap(10.0).center_y().px(10.0)
                            .child(text(g.name.clone()).font(k.ty.ui_medium).color(c.text_strong))
                            .child(count.unwrap_or_else(el))
                            .child(el().grow(1.0))
                            .child(small(format!("{n} PRs"), k, c.text_faint)))
                        .child(body),
                );
            }
            let hidden: Vec<&str> = s.groups.iter().filter(|g| g.hidden).map(|g| g.name.as_str()).collect();
            if !hidden.is_empty() {
                content = content.child(small(format!("Hidden: {}. Edit groups to show them.", hidden.join(", ")), k, c.text_faint).px(10.0));
            }
        }
        View::YourMove | View::Section(_) => {}
        View::Ball(b) => {
            let title = fixed_views().into_iter().find(|v| v.3 == View::Ball(*b)).map_or("", |v| v.1);
            let mut lanes = col().gap(22.0);
            let mut any = false;
            // Only workstreams with a PR in this view: an empty one would still take a gap.
            for (name, ..) in workstreams(s).into_iter().filter(|(n, ..)| !lane_items(s, n, Some(*b)).is_empty()) {
                any = true;
                lanes = lanes.child(lane(&name, s, k));
            }
            if !any {
                lanes = lanes.child(empty_state(*b, k));
            }
            content = content.child(col().gap(10.0).child(heading(title, Some(dot(ball_color(*b, k))), hint(), k)).child(lanes));
        }
        View::Workstream(name) => {
            let prs = lane_items(s, name, None);
            let mut body = col().gap(1.0);
            for p in &prs {
                body = body.child(lane_row(p, s, k));
            }
            content = content.child(
                col().gap(14.0)
                    .child(heading(name, Some(open_in_amp(&prs, k)), hint(), k))
                    .child(catch_up_card(&prs, s, k))
                    .child(eyebrow(&format!("{} PRs", prs.len()), k).px(10.0))
                    .child(body),
            );
        }
    }
    col().grow(1.0).h_full().min_w(0.0).min_h(0.0).fill(c.bg_base).child(kept_scroll(content, s))
}

/// A list's scroll viewport that comes back where you left it, per screen and view.
pub fn kept_scroll(content: El, s: &State) -> El {
    let key = format!("list-{:?}-{:?}", s.screen, s.view);
    let at = s.list_scroll.borrow().get(&key).copied().unwrap_or(0.0);
    let (saved, k) = (s.list_scroll.clone(), key.clone());
    col().key(key.clone()).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default())
        .on_scroll_offset(move |p| {
            saved.borrow_mut().insert(k.clone(), p.offset[1]);
        })
        .on_mount(move |_: &mut State, tx: &mut Tx| {
            if at > 0.0 {
                tx.scroll_to_y(key.clone(), at);
            }
        })
        .child(content)
}

/// How a thread's agent is doing, in a word and a colour.
fn agent_state(state: Option<&str>, waiting: bool, k: &Kit) -> (&'static str, Color) {
    let c = &k.c;
    match state {
        _ if waiting => ("Waiting on you", c.warning.icon),
        Some("error") => ("Stopped on an error", c.danger.icon),
        Some("idle") | None => ("Idle", c.text_faint),
        Some(_) => ("Working", ball_color(Ball::Agent, k)),
    }
}

fn clip(t: &str, n: usize) -> String {
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= n { t } else { format!("{}…", t.chars().take(n).collect::<String>()) }
}

fn when(at: &str) -> String {
    crate::unix(at).map_or_else(String::new, crate::ago)
}

/// Catching up on a workstream: what its agent is doing, what you last asked, what it said
/// since, and how the threads under its PRs are doing. Reply writes to the thread.
fn catch_up_card(prs: &[&Item], s: &State, k: &Kit) -> El {
    let c = &k.c;
    let Some((ws, first)) = prs.iter().find_map(|i| i.workstream.as_ref().map(|w| (w, i.pr.number))) else {
        return small("No thread linked. Add a `Thread:` line to a PR body to follow its agent here.", k, c.text_faint).px(10.0);
    };
    let card = col().w_full().gap(12.0).padding(16.0).radius(k.radius.md).fill(c.layer_01).border(1.0, c.border_weak);
    let Some(cu) = s.catch_ups.get(&ws.id) else {
        return card.child(row().gap(8.0).center_y().child(Spinner::new().size(12.0).build(k)).child(small("Reading the thread…", k, c.text_muted)));
    };
    let (label, color) = agent_state(cu.state.as_deref(), cu.waiting, k);
    let sending = s.sends.doing(first).filter(|_| s.draft.is_none());
    let reply: El = if s.draft.as_ref().is_some_and(|d| d.pr == first && d.kind == DraftKind::Thread) {
        draft_box(s, k)
    } else if let Some(doing) = sending {
        row().gap(8.0).center_y().child(Spinner::new().size(12.0).build(k)).child(small(doing.to_string(), k, c.text_muted))
    } else {
        el()
    };
    let mut card = card
        .child(
            row().w_full().gap(10.0).center_y()
                .child(dot(color))
                .child(text(label).font(k.ty.small_medium).color(color))
                .child(text(cu.status.clone().unwrap_or_default()).font(k.ty.ui_medium).color(c.text_strong).truncate().shrink().grow(1.0))
                .child(small(cu.updated.as_deref().map(when).unwrap_or_default(), k, c.text_faint))
                .child(Button::new("Reply").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).shortcut("M").on_press(move |s: &mut State| s.start_draft(first, DraftKind::Thread)).build(k)),
        );
    if let Some(you) = &cu.you {
        card = card.child(
            row().w_full().gap(12.0)
                .child(col().w(92.0).gap(2.0).child(eyebrow("You", k)).child(small(when(&you.at), k, c.text_faint)))
                .child(text(clip(&you.text, 320)).font(k.ty.text_small).color(c.text_muted).wrap().grow(1.0).min_w(0.0)),
        );
    }
    let n = cu.since.len();
    let mut since = col().w_full().gap(10.0);
    for (j, m) in cu.since.iter().enumerate() {
        // The latest message is the one to act on, so it shows whole; earlier ones are context.
        let body = if j + 1 == n {
            Markdown::new(m.text.clone()).on_link(|_: &mut State, url: &str| baton_core::act::open(url)).build(k).grow(1.0).min_w(0.0)
        } else {
            text(clip(&m.text, 220)).font(k.ty.text_small).color(c.text_muted).wrap().grow(1.0).min_w(0.0)
        };
        let side = col().w(92.0).gap(2.0).child(if j == 0 { eyebrow("Agent since", k) } else { el() }).child(small(when(&m.at), k, c.text_faint));
        since = since.child(row().w_full().gap(12.0).child(side).child(body));
    }
    card = card.child(if n == 0 {
        row().w_full().gap(12.0)
            .child(el().w(92.0).child(eyebrow("Agent since", k)))
            .child(small(if cu.running() { "Working on it, nothing to read yet." } else { "No reply since." }, k, c.text_faint))
    } else {
        since
    });
    card = card.child(reply);
    // The threads that own this workstream's PRs, when they aren't the workstream itself.
    let mut seen = Vec::new();
    let mut kids = col().w_full().gap(4.0);
    for i in prs {
        let Some(t) = i.thread.as_ref().filter(|t| t.id != ws.id && !seen.contains(&t.id)) else { continue };
        seen.push(t.id.clone());
        let kid = s.catch_ups.get(&t.id);
        let (label, color) = agent_state(kid.map_or(t.state.as_deref(), |c| c.state.as_deref()), kid.is_some_and(|c| c.waiting), k);
        let u = t.url.clone();
        kids = kids.child(
            row().w_full().gap(10.0).center_y().px(6.0).py(4.0).radius(k.radius.sm).hover_fill(c.hover)
                .on_press(move |_: &mut State| baton_core::act::open(&u))
                .child(dot(color))
                .child(text(t.title.clone()).font(k.ty.ui).color(c.text_base).truncate().shrink())
                .child(small(kid.and_then(|c| c.status.clone()).unwrap_or_default(), k, c.text_faint).truncate().shrink().grow(1.0))
                .child(small(label, k, color)),
        );
    }
    if !seen.is_empty() {
        card = card.child(col().w_full().gap(6.0).child(eyebrow("Threads on these PRs", k)).child(kids));
    }
    card
}

/// The draft box: editable, sent only on ⌘Enter.
pub fn draft_box(s: &State, k: &Kit) -> El {
    let c = &k.c;
    let Some(d) = &s.draft else { return el() };
    let target = match d.kind {
        DraftKind::Approve => "Approve on GitHub (optional comment)".to_string(),
        DraftKind::RequestChanges => "Request changes on GitHub".to_string(),
        DraftKind::Review => "Review comment on GitHub".to_string(),
        DraftKind::Comment => d.at.as_ref().map_or("Comment on GitHub".into(), |(p, _, l)| format!("Comment on {}:{l}", p.rsplit('/').next().unwrap_or(p))),
        DraftKind::Body => "Description on GitHub".to_string(),
        DraftKind::Note => "Comment on GitHub".to_string(),
        DraftKind::Edit(_) => "Your comment on GitHub".to_string(),
        DraftKind::Reply => "Reply on GitHub".to_string(),
        DraftKind::Resolve(r) => format!("{} the thread on GitHub", if r { "Resolve" } else { "Reopen" }),
        DraftKind::Thread => format!("Thread: {}", s.item(d.pr).and_then(|i| i.workstream.as_ref()).map_or("", |w| w.title.as_str())),
        DraftKind::Squash | DraftKind::Rebase | DraftKind::AutoSquash => format!("Merge into {}", s.item(d.pr).map_or("main".into(), |i| i.pr.base.clone())),
        DraftKind::Close => format!("Close #{} on GitHub", d.pr),
        DraftKind::Action => match s.item(d.pr).and_then(|i| i.action) {
            Some(baton_core::Action::AskSlackReview) => format!("Slack #{}", baton_core::act::slack_channel()),
            _ => s.item(d.pr).and_then(|i| i.thread.as_ref()).map_or("GitHub".into(), |t| format!("Thread: {}", t.title)),
        },
    };
    col()
        .w_full()
        .gap(8.0)
        .padding(12.0)
        .radius(k.radius.md)
        .fill(c.layer_01)
        .border(1.0, c.border_strong)
        .child(small(format!("DRAFT → {target}"), k, c.text_faint))
        .child(match d.kind {
            DraftKind::Squash | DraftKind::Rebase | DraftKind::AutoSquash => {
                let at = match d.kind { DraftKind::Squash => 0, DraftKind::Rebase => 1, _ => 2 };
                SegmentedControl::new(&["Squash", "Rebase", "When CI passes"], Some(at))
                    .on_pick(|s: &mut State, n, _: &mut Tx| {
                        if let Some(d) = s.draft.as_mut() {
                            d.kind = [DraftKind::Squash, DraftKind::Rebase, DraftKind::AutoSquash][n.min(2)];
                        }
                    })
                    .build(k)
            }
            _ => el(),
        })
        .child(if d.kind == DraftKind::Rebase {
            small("Adds each commit onto the base branch as it is, so there's no message to write.", k, c.text_muted).wrap()
        } else if d.kind == DraftKind::Close {
            small("Closes the PR without merging. The branch stays, so you can reopen it on GitHub.", k, c.text_muted).wrap()
        } else {
            TextArea::new(&d.edit).width(None).rows(if d.kind == DraftKind::Squash { 3 } else { 6 }).on_edit(|s: &mut State| &mut s.draft.as_mut().unwrap().edit).build(k)
        })
        .child(
            row().gap(8.0)
                .child(Button::new(match d.kind {
                    DraftKind::Squash | DraftKind::Rebase => "Merge",
                    DraftKind::AutoSquash => "Merge when CI passes",
                    DraftKind::Close => "Close PR",
                    _ => "Send",
                }).variant(ButtonVariant::Contrast).control_size(ControlSize::Small).shortcut("⌘↵").on_press(|s: &mut State| s.send_draft()).build(k).grow(1.0))
                .child(Button::new("Discard").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).shortcut("Esc").on_press(|s: &mut State| s.discard_draft()).build(k)),
        )
}

/// What is being sent for a PR, with a spinner, or how the last send ended.
pub fn send_status(s: &State, num: u32, k: &Kit) -> El {
    let c = &k.c;
    match s.sends.get(num) {
        Some(SendState::Sending { doing, .. }) => row().gap(8.0).center_y().child(Spinner::new().size(12.0).build(k)).child(small(doing.clone(), k, c.text_muted).truncate().shrink()),
        Some(SendState::Done(Ok(m))) => row().gap(6.0).center_y().child(small("✓", k, c.success.icon)).child(small(m.clone(), k, c.text_muted).truncate().shrink()),
        Some(SendState::Done(Err(e))) => text(format!("Not sent: {e}")).font(k.ty.text_small).color(c.danger.icon).wrap(),
        None => el(),
    }
}

pub fn thread_link(i: &Item, k: &Kit) -> El {
    let c = &k.c;
    let Some(t) = &i.thread else {
        return text("No thread linked. Add a `Thread:` line to the PR body.").font(k.ty.text_small).color(c.text_faint).wrap();
    };
    let url = t.url.clone();
    let state = t.state.as_deref().unwrap_or("unknown");
    row().w_full().gap(10.0).center_y()
        .child(dot(if t.running() { ball_color(Ball::Agent, k) } else { c.text_faint }))
        .child(
            col().grow(1.0).shrink().gap(2.0)
                .child(text(t.title.clone()).font(k.ty.ui_medium).color(c.text_base).truncate())
                .child(small(format!("{state} · found by {}", i.linked_by.as_deref().unwrap_or("?")), k, c.text_faint)),
        )
        .child(Button::new("Open in Amp").variant(ButtonVariant::Outline).control_size(ControlSize::Small).on_press(move |_: &mut State| baton_core::act::open(&url)).build(k))
}

/// The brief's call, such as "Safe to approve", with why. Nothing for briefs written before calls.
pub fn call_view(b: &Brief, k: &Kit) -> El {
    let (label, variant) = match b.call.as_str() {
        "approve" => ("Safe to approve", BadgeVariant::Success),
        "skim" => ("Skim it", BadgeVariant::Warning),
        "read" => ("Read it", BadgeVariant::Danger),
        _ => return el(),
    };
    col().w_full().gap(6.0)
        .child(row().child(Badge::new(label).variant(variant).build(k)))
        .child(text(b.why.clone()).font(k.ty.text_small).color(k.c.text_base).wrap())
}

/// The AI brief, laid out to scan: the summary, then each place to look with its file and line.
pub fn brief_view(b: &Brief, k: &Kit) -> El {
    let c = &k.c;
    let mut looks = col().gap(12.0);
    for (n, l) in b.looks.iter().enumerate() {
        let file = l.path.rsplit('/').next().unwrap_or(&l.path).to_string();
        looks = looks.child(
            row().w_full().gap(10.0)
                .child(row().size(18.0, 18.0).radius(9.0).center().fill(c.layer_03).child(text(format!("{}", n + 1)).font(k.ty.small_medium).color(pod_color())))
                .child(
                    col().grow(1.0).shrink().gap(3.0)
                        .child(text(format!("{file}:{}", l.line)).font(k.ty.mono).color(c.text_muted).truncate())
                        .child(text(l.note.clone()).font(k.ty.text_small).color(c.text_base).wrap()),
                ),
        );
    }
    let mut out = col().w_full().gap(10.0).child(call_view(b, k)).child(text(b.summary.clone()).font(k.ty.text_small).color(c.text_base).wrap());
    if !b.looks.is_empty() {
        out = out.child(el().h(2.0)).child(eyebrow("Worth a look", k)).child(looks);
    }
    out
}

pub fn inspector(s: &State, k: &Kit) -> El {
    let c = &k.c;
    let shell = |body: El| {
        col().w(360.0).h_full().fill(c.bg_deep).border_sides([0.0, 0.0, 0.0, 1.0], c.border_weak).child(col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body))
    };
    if visible(s).is_empty() {
        return shell(el());
    }
    let Some(i) = s.selected_item() else { return shell(el()) };
    let num = i.pr.number;
    let checks = match i.pr.checks.as_str() {
        "SUCCESS" => Badge::new("CI passing").variant(BadgeVariant::Success).build(k),
        "FAILURE" | "ERROR" => Badge::new("CI failing").variant(BadgeVariant::Danger).build(k),
        "" => el(),
        _ => Badge::new("CI running").variant(BadgeVariant::Subtle).build(k),
    };
    let header = col().gap(6.0)
        .child(row().gap(8.0).center_y().child(text(format!("#{num}")).font(k.ty.mono).color(c.text_muted)).child(stack_tag(i, k)).child(checks))
        .child(text(i.pr.title.clone()).font(k.ty.body_medium).color(c.text_strong).wrap())
        .child(small(format!("{} · +{} −{} · {} files", i.pr.author, i.pr.additions, i.pr.deletions, i.pr.files), k, c.text_faint));

    let actions = if s.draft.as_ref().is_some_and(|d| d.pr == num && d.kind != DraftKind::Thread) {
        draft_box(s, k)
    } else {
        let u = i.pr.url.clone();
        let mut a = col().w_full().gap(8.0);
        if let Some(act) = i.action.filter(|_| !s.sends.doing(num).is_some()) {
            a = a.child(Button::new(act.label()).variant(ButtonVariant::Contrast).shortcut("D").on_press(move |s: &mut State| s.start_draft(num, DraftKind::Action)).build(k).w_full());
        }
        a.child(send_status(s, num, k)).child(
            row().gap(8.0)
                .child(Button::new("Open PR").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).shortcut("↵").on_press(move |s: &mut State| s.open_pr(num)).build(k).grow(1.0))
                .child(Button::new("GitHub").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |_: &mut State| baton_core::act::open(&u)).build(k).grow(1.0))
                .child(Button::new("Copy").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).shortcut("⌘C").on_press(move |s: &mut State, tx: &mut Tx| s.copy_pr(num, tx)).build(k).grow(1.0))
                .child(if i.stack.is_some() { Button::new("Copy stack").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).shortcut("⌘⇧C").on_press(move |s: &mut State, tx: &mut Tx| s.copy_stack(num, tx)).build(k).grow(1.0) } else { el() }),
        )
    };
    let next = col().w_full().gap(10.0).padding(14.0).radius(k.radius.lg).fill(c.layer_01).border(1.0, c.border_weak)
        .child(eyebrow("Who has the ball", k))
        .child(row().gap(8.0).center_y().child(dot(ball_color(i.ball, k))).child(text(i.ball.label()).font(k.ty.ui_medium).color(ball_color(i.ball, k))))
        .child(text(i.why.clone()).font(k.ty.text_small).color(c.text_muted).wrap())
        .child(actions);

    let brief = match s.briefs.get(&num) {
        Some(b) => brief_view(b, k),
        None if s.briefing.contains(&num) => row().gap(8.0).center_y().child(Spinner::new().size(12.0).build(k)).child(small("Writing the brief…", k, c.text_muted)),
        None => small("No brief yet.", k, c.text_faint),
    };
    let body = col().w_full().padding(20.0).gap(22.0)
        .child(header)
        .child(next)
        .child(col().w_full().gap(8.0).child(eyebrow("Agent thread", k)).child(thread_link(i, k)))
        .child(col().w_full().gap(10.0).child(row().gap(8.0).center_y().child(dot(pod_color())).child(eyebrow("AI brief", k))).child(brief))
        .child(text(format!("Agents see this with `baton pr {num} --json`")).font(k.ty.small).color(c.text_faint));
    shell(body)
}
