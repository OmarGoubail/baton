//! The phone screens. One column, 44 pt touch targets, actions in a bottom bar above the home
//! indicator, and every send behind the Confirm screen's hold-to-send.

use std::time::Duration;

use baton_core::{Ball, Comment, Item, Kind};
use rune::{Color, Cx, El, Haptic, ImpactStrength, ScrollSpec, TextStyle, Tx, col, el, row, text, text_input};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Kit, TextArea};

use crate::{Screen, State, Step, Verdict};

/// How long you hold Send on Confirm before the review goes out.
const HOLD: Duration = Duration::from_millis(800);

fn style(base: TextStyle, size: f32, weight: f32) -> TextStyle {
    TextStyle { size, weight, ..base }
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let k = Kit::neutral(cx.system_dark()).with_text_scale(1.15);
    let [top, right, bottom, left] = cx.safe_area();
    let bottom = bottom.max(cx.keyboard_inset());
    let (title, body, bar): (String, El, Option<El>) = match s.screen() {
        Screen::Pair => (String::new(), pair_page(s, &k), Some(pair_bar(s, &k))),
        Screen::Inbox => (String::new(), inbox(s, &k), None),
        Screen::Pr(n) => (format!("#{n}"), pr_page(s, n, &k), pr_bar(s, n, &k)),
        Screen::File(n, f) => match file_title(s, n, f) {
            Some(t) => (t, file_page(s, n, f, &k), Some(file_bar(s, n, f, &k))),
            None => (String::new(), loading(s, n, &k), None),
        },
        Screen::Review(n) => (format!("Review #{n}"), review_page(s, &k), Some(review_bar(s, n, &k))),
        Screen::Confirm(n) => ("Confirm".into(), confirm_page(s, n, &k), Some(confirm_bar(s, n, &k))),
    };
    let mut page = col().w_full().h_full().fill(k.c.bg_base).pt(top).pl(left).pr(right);
    if !matches!(s.screen(), Screen::Inbox | Screen::Pair) {
        page = page.child(nav(&title, &k)).child(rule(&k));
    }
    page = page.child(col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body));
    match bar {
        Some(b) => page.child(rule(&k)).child(col().w_full().px(16.0).pt(10.0).pb(bottom.max(10.0)).gap(8.0).fill(k.c.layer_01).child(b)),
        None => page.pb(bottom),
    }
}

fn rule(k: &Kit) -> El {
    el().w_full().h(1.0).fill(k.c.border_weak)
}

fn nav(title: &str, k: &Kit) -> El {
    row()
        .w_full()
        .h(48.0)
        .px(8.0)
        .center_y()
        .child(
            row().w(96.0).h(44.0).center_y().px(8.0).role("button").label("Back").on_press(|s: &mut State| s.back())
                .child(text("‹ Back").font(style(k.ty.ui, 17.0, 400.0)).color(k.c.text_accent)),
        )
        .child(row().grow(1.0).min_w(0.0).center().child(text(title.to_string()).font(style(k.ty.ui, 17.0, 600.0)).color(k.c.text_strong).truncate().shrink()))
        .child(el().w(96.0))
}

fn loading(s: &State, n: u32, k: &Kit) -> El {
    if let Some(e) = s.detail_errors.get(&n) {
        return col().w_full().padding(24.0).gap(12.0)
            .child(card(k).padding(14.0).fill(k.c.danger.bg).child(small(e.clone(), k, k.c.danger.fg).wrap()))
            .child(Button::new("Try again").variant(ButtonVariant::Outline).control_size(ControlSize::Large).on_press(move |s: &mut State| s.load_detail(n, true)).build(k));
    }
    col().w_full().padding(32.0).center().child(text("Loading…").font(k.ty.ui).color(k.c.text_muted))
}

fn small(t: impl Into<String>, k: &Kit, c: Color) -> El {
    text(t.into()).font(k.ty.small).color(c)
}

fn heading(t: &str, k: &Kit) -> El {
    text(t.to_uppercase()).font(style(k.ty.small_medium, 12.0, 600.0)).color(k.c.text_muted).pl(4.0)
}

fn card(k: &Kit) -> El {
    col().w_full().radius(14.0).fill(k.c.layer_01).border(1.0, k.c.border_weak)
}

fn section(title: &str, body: El, k: &Kit) -> El {
    col().w_full().gap(8.0).child(heading(title, k)).child(body)
}

pub fn ball_color(b: Ball, k: &Kit) -> Color {
    match b {
        Ball::You => k.c.warning.icon,
        Ball::Reviewer => k.c.info.icon,
        Ball::Agent => rune::oklch(0.68, 0.16, 300.0),
        Ball::Ready => k.c.success.icon,
        _ => k.c.text_faint,
    }
}

fn dot(c: Color) -> El {
    el().size(10.0, 10.0).radius(5.0).fill(c)
}

fn call_badge(call: &str, k: &Kit) -> El {
    match call {
        "approve" => Badge::new("Safe to approve").variant(BadgeVariant::Success).build(k),
        "skim" => Badge::new("Skim it").variant(BadgeVariant::Warning).build(k),
        "read" => Badge::new("Read it").variant(BadgeVariant::Danger).build(k),
        _ => el(),
    }
}

fn ago(secs: u64) -> String {
    let d = baton_core::db::now().saturating_sub(secs);
    if d < 60 { "just now".into() } else if d < 3600 { format!("{} min ago", d / 60) } else if d < 86400 { format!("{} h ago", d / 3600) } else { format!("{} d ago", d / 86400) }
}

fn short(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

fn dir(path: &str) -> String {
    path.rsplit_once('/').map_or(String::new(), |(d, _)| d.to_string())
}

fn is_bot(author: &str) -> bool {
    author.ends_with("[bot]") || author == "coderabbitai"
}

// Pairing

fn pair_page(s: &State, k: &Kit) -> El {
    let field = |edit: &rune::TextEdit, key: &str, label: &str, hint: &str, secure: bool, f: fn(&mut State) -> &mut rune::TextEdit| {
        let mut input = text_input(edit, style(k.ty.ui, 16.0, 400.0))
            .key(key)
            .label(label)
            .color(k.c.text_strong)
            .placeholder(hint, k.c.text_faint)
            .on_edit(f)
            .w_full()
            .min_h(48.0)
            .px(12.0)
            .py(12.0)
            .radius(12.0)
            .fill(k.c.layer_01)
            .border(1.0, k.c.border_base);
        if secure {
            input = input.secure();
        }
        col().w_full().gap(6.0).child(heading(label, k)).child(input)
    };
    let mut page = col().w_full().px(16.0).pt(24.0).pb(24.0).gap(18.0)
        .child(col().gap(6.0).child(text("Baton").font(style(k.ty.ui, 34.0, 700.0)).color(k.c.text_strong))
            .child(small("Connect to your Baton service. It runs on your tailnet and keeps your GitHub and Amp sign-in; this phone keeps only a device token, in the Keychain.", k, k.c.text_muted).wrap()))
        .child(field(&s.pair_url, "pair-url", "Service address", "https://host.tailnet.ts.net:8448", false, |s| &mut s.pair_url))
        .child(field(&s.pair_token, "pair-token", "Device token", "From baton-serve device add", true, |s| &mut s.pair_token))
        .child(small("Or open the baton://pair link that baton-serve device add prints, or paste it into the address.", k, k.c.text_faint).wrap());
    if let Some(e) = &s.pair_error {
        page = page.child(card(k).padding(14.0).fill(k.c.danger.bg).child(small(e.clone(), k, k.c.danger.fg).wrap()));
    }
    page
}

fn pair_bar(s: &State, k: &Kit) -> El {
    let label = if s.pairing { "Connecting…" } else { "Connect" };
    Button::new(label).variant(ButtonVariant::Contrast).control_size(ControlSize::Large).disabled(s.pairing).on_press(|s: &mut State| s.pair()).build(k).w_full()
}

// Inbox

/// One PR as a tappable row: ball, number, stack place, brief call, size, title, and why.
fn pr_row(s: &State, i: &Item, k: &Kit) -> El {
    let n = i.pr.number;
    let call = s.data.as_ref().and_then(|d| d.calls.get(&n)).map(|c| c.0.as_str()).unwrap_or("");
    let mut meta = row().w_full().gap(8.0).center_y().child(text(format!("#{n}")).font(k.ty.mono).color(k.c.text_muted));
    if let Some(st) = &i.stack {
        meta = meta.child(Badge::new(format!("{}/{}", st.pos, st.len)).variant(BadgeVariant::Subtle).mono().build(k));
    }
    if i.pr.draft {
        meta = meta.child(Badge::new("Draft").variant(BadgeVariant::Subtle).build(k));
    }
    meta = meta
        .child(call_badge(call, k))
        .child(el().grow(1.0))
        .child(text(format!("+{}", i.pr.additions)).font(k.ty.mono).color(k.c.success.icon))
        .child(text(format!("−{}", i.pr.deletions)).font(k.ty.mono).color(k.c.danger.icon));
    row()
        .w_full()
        .min_h(64.0)
        .px(14.0)
        .py(12.0)
        .gap(12.0)
        .role("button")
        .label(format!("PR {n}: {}", i.pr.title))
        .press_fill(k.c.layer_02)
        .on_press(move |s: &mut State| s.push(Screen::Pr(n)))
        .child(col().pt(6.0).child(dot(ball_color(i.ball, k))))
        .child(
            col().grow(1.0).min_w(0.0).gap(4.0)
                .child(meta)
                .child(text(i.pr.title.clone()).font(style(k.ty.ui, 16.0, 500.0)).color(k.c.text_strong).wrap())
                .child(small(i.why.clone(), k, if i.ball == Ball::You { k.c.warning.fg } else { k.c.text_muted }).wrap()),
        )
}

fn rows(s: &State, items: &[&Item], k: &Kit, head: Option<El>) -> El {
    let mut c = card(k);
    if let Some(h) = head {
        c = c.child(h);
    }
    for (x, i) in items.iter().enumerate() {
        if x > 0 {
            c = c.child(rule(k));
        }
        c = c.child(pr_row(s, i, k));
    }
    c
}

fn inbox(s: &State, k: &Kit) -> El {
    let mut list = col().w_full().px(16.0).pt(8.0).pb(24.0).gap(22.0);
    let sub = match &s.data {
        Some(d) => {
            let st = &d.status;
            let state = if st.syncing || s.loading { "syncing…".to_string() } else { format!("synced {}", ago(d.snap.synced_at)) };
            let brief = st.briefing.map(|n| format!(" · briefing #{n}")).unwrap_or_default();
            format!("{} · {} · {state}{brief}", d.repo, d.snap.viewer)
        }
        None if s.loading => "Loading…".into(),
        None => "Not connected".into(),
    };
    let busy = s.loading || s.data.as_ref().is_some_and(|d| d.status.syncing);
    list = list.child(
        row().w_full().center_y().gap(8.0)
            .child(col().grow(1.0).min_w(0.0).gap(2.0).child(text("Baton").font(style(k.ty.ui, 32.0, 700.0)).color(k.c.text_strong)).child(small(sub, k, k.c.text_muted).wrap()))
            .child(Button::new(if busy { "Syncing" } else { "Sync" }).variant(ButtonVariant::Outline).control_size(ControlSize::Large).disabled(busy).on_press(|s: &mut State| s.refresh(true)).build(k)),
    );
    let error = s.error.clone().or_else(|| s.data.as_ref()?.status.error.clone().map(|e| format!("Last sync failed: {e}")));
    if let Some(e) = error {
        list = list.child(card(k).padding(14.0).fill(k.c.danger.bg).border(1.0, k.c.danger.border).child(small(e, k, k.c.danger.fg).wrap()));
    }
    // A free team's install stops opening after 7 days; the Mac's renew job replaces it first.
    if let Some(left) = crate::store::build_expires().map(|t| t.saturating_sub(baton_core::db::now())).filter(|l| *l < 3 * 86400) {
        let when = if left >= 86400 { format!("{} d {} h", left / 86400, left % 86400 / 3600) } else { format!("{} h", left / 3600) };
        let msg = format!("This install stops opening in {when}. Your Mac renews it when this phone is on its network. If this stays, run ios/install.sh there.");
        list = list.child(card(k).padding(14.0).fill(k.c.warning.bg).border(1.0, k.c.warning.border).child(small(msg, k, k.c.warning.fg).wrap()));
    }
    let Some(d) = &s.data else { return list.child(settings_link(k)) };
    let snap = &d.snap;

    let yours: Vec<&Item> = snap.items.iter().filter(|i| i.ball == Ball::You).collect();
    list = list.child(if yours.is_empty() {
        section("Your move", card(k).padding(14.0).child(small("Nothing waits on you.", k, k.c.text_muted)), k)
    } else {
        section(&format!("Your move · {}", yours.len()), rows(s, &yours, k, None), k)
    });

    // Your PRs by agent thread, each stack drawn top-down, as it merges bottom-up.
    let mut streams: Vec<(String, Vec<&Item>)> = Vec::new();
    for i in snap.items.iter().filter(|i| i.kind == Kind::Mine) {
        let name = i.workstream.as_ref().map_or("Unlinked".to_string(), |w| w.title.clone());
        match streams.iter_mut().find(|w| w.0 == name) {
            Some(w) => w.1.push(i),
            None => streams.push((name, vec![i])),
        }
    }
    if !streams.is_empty() {
        let mut mine = col().w_full().gap(10.0).child(heading("My work by agent thread", k));
        for (name, mut prs) in streams {
            prs.sort_by_key(|i| std::cmp::Reverse(i.stack.as_ref().map_or((i.pr.number, 0), |st| (st.bottom, st.pos))));
            let running = prs.iter().any(|i| i.thread.as_ref().is_some_and(|t| t.running()));
            let thread = prs.iter().find_map(|i| i.workstream.clone());
            let state = if thread.is_none() { "no thread" } else if running { "agent working" } else { "agent idle" };
            let mut head = row().w_full().px(14.0).pt(12.0).pb(4.0).gap(8.0).center_y()
                .child(text(name.clone()).font(style(k.ty.ui, 16.0, 600.0)).color(k.c.text_strong).truncate().shrink())
                .child(row().gap(5.0).center_y().child(dot(if running { ball_color(Ball::Agent, k) } else { k.c.text_faint })).child(small(state, k, k.c.text_muted)))
                .child(el().grow(1.0));
            if let Some(t) = thread {
                let url = t.url.clone();
                head = head.child(Button::new("Open in Amp").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |_: &mut State, tx: &mut Tx| {
                    let _ = tx.open_url(&url);
                }).build(k));
            }
            let mut c = rows(s, &prs, k, Some(head));
            if prs.iter().any(|i| i.stack.is_some()) {
                c = c.child(small(format!("merges into {}", prs.last().map_or("main", |i| i.pr.base.as_str())), k, k.c.text_faint).px(14.0).pb(12.0));
            }
            mine = mine.child(c);
        }
        list = list.child(mine);
    }

    for (kind, title) in [(Kind::ReviewRequest, "Asked to review"), (Kind::Team, "Team")] {
        let items: Vec<&Item> = snap.items.iter().filter(|i| i.kind == kind && i.ball != Ball::You).collect();
        if !items.is_empty() {
            list = list.child(section(&format!("{title} · {}", items.len()), rows(s, &items, k, None), k));
        }
    }
    list.child(settings_link(k))
}

fn settings_link(k: &Kit) -> El {
    row().w_full().pt(8.0).center()
        .child(Button::new("Disconnect this phone").variant(ButtonVariant::GhostMuted).control_size(ControlSize::Small).on_press(|s: &mut State| s.unpair()).build(k))
}

// PR

fn pr_page(s: &State, n: u32, k: &Kit) -> El {
    let Some(i) = s.item(n) else { return loading(s, n, k) };
    let d = s.details.get(&n);
    let files = i.pr.files;
    let mut page = col().w_full().px(16.0).pt(14.0).pb(24.0).gap(18.0);
    page = page.child(
        col().w_full().gap(6.0)
            .child(text(i.pr.title.clone()).font(style(k.ty.ui, 22.0, 700.0)).color(k.c.text_strong).wrap())
            .child(small(format!("{} · +{} −{} · {files} file{} · {} ← {}", i.pr.author, i.pr.additions, i.pr.deletions, if files == 1 { "" } else { "s" }, i.pr.base, i.pr.head), k, k.c.text_muted).wrap()),
    );
    let url = i.pr.url.clone();
    page = page.child(
        card(k).padding(14.0).gap(6.0)
            .child(row().w_full().gap(8.0).center_y().child(dot(ball_color(i.ball, k))).child(text(format!("Ball: {}", i.ball.label())).font(style(k.ty.ui, 15.0, 600.0)).color(k.c.text_strong)).child(el().grow(1.0))
                .child(Button::new("GitHub").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |_: &mut State, tx: &mut Tx| {
                    let _ = tx.open_url(&url);
                }).build(k)))
            .child(small(i.why.clone(), k, k.c.text_base).wrap()),
    );
    if let (Some(st), Some(data)) = (&i.stack, &s.data) {
        let mut chips = row().w_full().gap(6.0);
        let mut stack: Vec<&Item> = data.snap.items.iter().filter(|o| o.stack.as_ref().is_some_and(|x| x.bottom == st.bottom)).collect();
        stack.sort_by_key(|o| o.stack.as_ref().map_or(0, |x| x.pos));
        for o in stack {
            let m = o.pr.number;
            let on = m == n;
            chips = chips.child(
                row().h(40.0).px(12.0).gap(6.0).center_y().radius(20.0).fill(if on { k.c.layer_03 } else { k.c.layer_01 }).border(1.0, if on { k.c.border_strong } else { k.c.border_weak })
                    .role("button").label(format!("Stack PR {m}"))
                    .on_press(move |s: &mut State| if !on { s.push(Screen::Pr(m)) })
                    .child(dot(ball_color(o.ball, k)))
                    .child(text(format!("{}", o.stack.as_ref().map_or(0, |x| x.pos))).font(k.ty.mono).color(k.c.text_strong)),
            );
        }
        page = page.child(section(&format!("Stack · {} of {} · bottom first", st.pos, st.len), chips, k));
    }
    if let Some(t) = &i.workstream {
        let url = t.url.clone();
        page = page.child(section("Agent thread", card(k).padding(14.0).child(
            row().w_full().gap(10.0).center_y()
                .child(col().grow(1.0).min_w(0.0).gap(2.0).child(text(t.title.clone()).font(style(k.ty.ui, 15.0, 600.0)).color(k.c.text_strong).wrap()).child(small(if t.running() { "agent working" } else { "agent idle" }, k, k.c.text_muted)))
                .child(Button::new("Open").variant(ButtonVariant::Outline).control_size(ControlSize::Large).on_press(move |_: &mut State, tx: &mut Tx| {
                    let _ = tx.open_url(&url);
                }).build(k)),
        ), k));
    }
    let Some(d) = d else { return page.child(loading(s, n, k)) };
    match &d.brief {
        Some(b) => {
            let mut c = card(k).padding(14.0).gap(10.0).child(row().w_full().gap(8.0).center_y().child(call_badge(&b.call, k)).child(small(b.why.clone(), k, k.c.text_muted).wrap().shrink()));
            c = c.child(text(b.summary.clone()).font(style(k.ty.ui, 15.0, 400.0)).color(k.c.text_base).wrap());
            for (x, l) in b.looks.iter().enumerate() {
                let f = d.files.iter().position(|f| f.path == l.path).unwrap_or(0);
                c = c.child(
                    row().w_full().gap(10.0).py(6.0).role("button").label(format!("{}:{}", l.path, l.line)).on_press(move |s: &mut State| s.push(Screen::File(n, f)))
                        .child(text(format!("{}", x + 1)).font(k.ty.mono).color(k.c.text_faint).w(16.0))
                        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(text(format!("{}:{}", short(&l.path), l.line)).font(k.ty.mono).color(k.c.text_accent)).child(small(l.note.clone(), k, k.c.text_base).wrap())),
                );
            }
            page = page.child(section("AI brief", c, k));
        }
        None if !i.pr.draft => {
            let note = if s.data.as_ref().and_then(|d| d.status.briefing) == Some(n) { "Baton is writing the brief now." } else { "No brief yet. The service writes one after its next sync." };
            page = page.child(section("AI brief", card(k).padding(14.0).child(small(note, k, k.c.text_muted).wrap()), k));
        }
        None => {}
    }
    if !d.checks.is_empty() {
        let fail: Vec<&str> = d.checks.iter().filter(|c| c.state == "fail").map(|c| c.name.as_str()).collect();
        let pending = d.checks.iter().filter(|c| c.state == "pending").count();
        let pass = d.checks.len() - fail.len() - pending;
        let (tone, line) = if !fail.is_empty() {
            (k.c.danger.icon, format!("{} failed: {}", fail.len(), fail.iter().take(3).copied().collect::<Vec<_>>().join(", ")))
        } else if pending > 0 {
            (k.c.warning.icon, format!("{pending} running, {pass} passed"))
        } else {
            (k.c.success.icon, format!("All {pass} passed"))
        };
        page = page.child(section("Checks", card(k).padding(14.0).child(row().w_full().gap(10.0).center_y().child(dot(tone)).child(small(line, k, k.c.text_base).wrap().shrink())), k));
    }
    let mut files_card = card(k);
    for (x, f) in d.files.iter().enumerate() {
        if x > 0 {
            files_card = files_card.child(rule(k));
        }
        let notes = d.comments.iter().filter(|c| c.path == f.path && c.reply_to == 0 && !c.resolved).count();
        let mut r = row().w_full().h(56.0).px(14.0).gap(10.0).center_y().role("button").label(f.path.clone()).press_fill(k.c.layer_02).on_press(move |s: &mut State| s.push(Screen::File(n, x)))
            .child(col().grow(1.0).min_w(0.0).child(text(short(&f.path)).font(style(k.ty.ui, 15.0, 500.0)).color(k.c.text_strong).truncate().shrink()).child(small(dir(&f.path), k, k.c.text_faint).truncate().shrink()));
        if notes > 0 {
            r = r.child(Badge::new(format!("{notes} open")).variant(BadgeVariant::Warning).build(k));
        }
        files_card = files_card.child(
            r.child(text(format!("+{}", f.add)).font(k.ty.mono).color(k.c.success.icon))
                .child(text(format!("−{}", f.del)).font(k.ty.mono).color(k.c.danger.icon))
                .child(text("›").font(style(k.ty.ui, 20.0, 400.0)).color(k.c.text_faint)),
        );
    }
    if d.files.is_empty() {
        files_card = files_card.padding(14.0).child(small("The diff isn't on the service yet. Sync and open the PR again.", k, k.c.text_muted).wrap());
    }
    page = page.child(section(&format!("Files · {}", d.files.len()), files_card, k));
    let talk: Vec<&Comment> = d.conversation.iter().filter(|c| !is_bot(&c.author) && (!c.body.trim().is_empty() || !c.state.is_empty())).collect();
    if !talk.is_empty() {
        let mut c = card(k).padding(14.0).gap(14.0);
        for m in talk.iter().rev().take(6).rev() {
            c = c.child(comment(m, k));
        }
        page = page.child(section(&format!("Conversation · {}", talk.len()), c, k));
    }
    let body: String = i.pr.body.chars().take(900).collect();
    if !body.trim().is_empty() {
        page = page.child(section("Description", card(k).padding(14.0).child(small(body, k, k.c.text_base).wrap()), k));
    }
    page
}

fn comment(c: &Comment, k: &Kit) -> El {
    let verdict = match c.state.as_str() {
        "APPROVED" => Badge::new("Approved").variant(BadgeVariant::Success).build(k),
        "CHANGES_REQUESTED" => Badge::new("Changes requested").variant(BadgeVariant::Danger).build(k),
        _ => el(),
    };
    let body: String = c.body.chars().take(500).collect();
    let mut col_ = col().w_full().gap(4.0).child(row().gap(8.0).center_y().child(text(c.author.clone()).font(style(k.ty.small_medium, 13.0, 600.0)).color(k.c.text_strong)).child(verdict));
    if !body.trim().is_empty() {
        col_ = col_.child(small(body, k, k.c.text_base).wrap());
    }
    col_
}

fn pr_bar(s: &State, n: u32, k: &Kit) -> Option<El> {
    let i = s.item(n)?;
    let viewer = s.data.as_ref().map(|d| d.snap.viewer.as_str()).unwrap_or("");
    if i.kind == Kind::Mine || i.pr.author == viewer {
        // Your own PR: no verdict. Merge, rebase and the thread sends come in phase 2.
        let label = i.action.map_or("Nothing to do", |a| a.label());
        return Some(col().w_full().gap(6.0).child(small(format!("Next: {label}. Own-PR actions are on the Mac for now."), k, k.c.text_muted).wrap()));
    }
    if !i.pr.is_open() {
        return Some(small(format!("This PR is {}.", i.pr.ended().unwrap_or("closed").to_lowercase()), k, k.c.text_muted));
    }
    let b = |v: Verdict, variant| Button::new(v.label()).variant(variant).control_size(ControlSize::Large).on_press(move |s: &mut State| s.start_review(n, v)).build(k).grow(1.0);
    Some(row().w_full().gap(8.0).child(b(Verdict::Approve, ButtonVariant::Contrast)).child(b(Verdict::RequestChanges, ButtonVariant::Outline)).child(b(Verdict::Comment, ButtonVariant::Outline)))
}

// File

fn file_title(s: &State, n: u32, f: usize) -> Option<String> {
    s.details.get(&n)?.files.get(f).map(|f| short(&f.path))
}

fn file_page(s: &State, n: u32, f: usize, k: &Kit) -> El {
    let Some(d) = s.details.get(&n) else { return loading(s, n, k) };
    let Some(file) = d.files.get(f) else { return loading(s, n, k) };
    let mono = style(k.ty.mono, 12.5, 400.0);
    let looks: Vec<&baton_core::Look> = d.brief.iter().flat_map(|b| b.looks.iter()).filter(|l| l.path == file.path).collect();
    let tops: Vec<&Comment> = d.comments.iter().filter(|c| c.path == file.path && c.reply_to == 0).collect();
    let mut lines = col().w_full();
    lines = lines.child(row().w_full().px(12.0).py(10.0).gap(8.0).child(small(file.path.clone(), k, k.c.text_muted).wrap().shrink().grow(1.0)).child(text(format!("+{} −{}", file.add, file.del)).font(k.ty.mono).color(k.c.text_muted)));
    // Comments GitHub no longer places on a line come first, as on the Mac.
    for c in tops.iter().filter(|c| c.line == 0) {
        lines = lines.child(thread(c, &d.comments, true, k));
    }
    for l in &file.lines {
        let (bg, fg, mark) = match l.kind {
            '+' => (k.c.success.bg, k.c.text_strong, "+"),
            '-' => (k.c.danger.bg, k.c.text_strong, "−"),
            '@' => (k.c.layer_02, k.c.text_muted, ""),
            _ => (k.c.bg_base, k.c.text_base, " "),
        };
        let num = l.new.or(l.old).map_or(String::new(), |x| x.to_string());
        let t = if l.kind == '@' { format!("⋯ {}", l.text) } else if l.text.is_empty() { " ".into() } else { l.text.clone() };
        lines = lines.child(
            row().w_full().fill(bg).py(1.5)
                .child(text(num).font(mono).color(k.c.text_faint).w(40.0).pl(6.0))
                .child(text(mark).font(mono).color(k.c.text_muted).w(14.0))
                .child(text(t).font(mono).color(fg).wrap().grow(1.0).min_w(0.0).pr(10.0)),
        );
        if l.kind == '-' {
            continue;
        }
        for look in looks.iter().filter(|x| l.new == Some(x.line)) {
            lines = lines.child(
                col().w_full().px(12.0).py(8.0).child(
                    card(k).padding(12.0).gap(4.0).fill(k.c.warning.bg).border(1.0, k.c.warning.border)
                        .child(text("AI brief").font(style(k.ty.small_medium, 12.0, 600.0)).color(k.c.warning.fg))
                        .child(small(look.note.clone(), k, k.c.text_base).wrap()),
                ),
            );
        }
        for c in tops.iter().filter(|c| c.line != 0 && l.new == Some(c.line)) {
            lines = lines.child(thread(c, &d.comments, false, k));
        }
    }
    lines.pb(24.0)
}

/// A review thread under its line: the first comment and its replies. Resolved ones fold to one line.
fn thread(top: &Comment, all: &[Comment], outdated: bool, k: &Kit) -> El {
    let replies: Vec<&Comment> = all.iter().filter(|c| c.reply_to == top.id).collect();
    let mut c = card(k).padding(12.0).gap(10.0);
    let mut head = row().w_full().gap(8.0).center_y().child(text(format!("{} comment{}", 1 + replies.len(), if replies.is_empty() { "" } else { "s" })).font(style(k.ty.small_medium, 12.0, 600.0)).color(k.c.text_muted));
    if top.resolved {
        head = head.child(Badge::new("Resolved").variant(BadgeVariant::Subtle).build(k));
    }
    if outdated {
        head = head.child(Badge::new(format!("Outdated, was line {}", top.original_line)).variant(BadgeVariant::Subtle).build(k));
    }
    c = c.child(head);
    if top.resolved {
        let gist: String = top.body.lines().next().unwrap_or("").chars().take(90).collect();
        c = c.child(small(format!("{}: {gist}", top.author), k, k.c.text_faint).truncate());
    } else {
        c = c.child(comment(top, k));
        for r in replies {
            c = c.child(comment(r, k));
        }
    }
    col().w_full().px(12.0).py(8.0).child(c)
}

fn file_bar(s: &State, n: u32, f: usize, k: &Kit) -> El {
    let count = s.details.get(&n).map_or(0, |d| d.files.len());
    let reviewable = s.item(n).is_some_and(|i| i.kind != Kind::Mine && i.pr.is_open() && s.data.as_ref().is_none_or(|d| d.snap.viewer != i.pr.author));
    let go = |to: usize| move |s: &mut State| {
        s.back();
        s.push(Screen::File(n, to));
    };
    let mut r = row().w_full().gap(8.0).center_y()
        .child(Button::new("‹ Prev").variant(ButtonVariant::Outline).control_size(ControlSize::Large).disabled(f == 0).on_press(go(f.saturating_sub(1))).build(k))
        .child(row().grow(1.0).center().child(small(format!("File {} of {count}", f + 1), k, k.c.text_muted)))
        .child(Button::new("Next ›").variant(ButtonVariant::Outline).control_size(ControlSize::Large).disabled(f + 1 >= count).on_press(go(f + 1)).build(k));
    if reviewable {
        r = r.child(Button::new("Review").variant(ButtonVariant::Contrast).control_size(ControlSize::Large).on_press(move |s: &mut State| s.start_review(n, Verdict::Approve)).build(k));
    }
    r
}

// Review and Confirm

fn review_page(s: &State, k: &Kit) -> El {
    let Some(d) = &s.draft else { return col() };
    let mut page = col().w_full().px(16.0).pt(16.0).pb(24.0).gap(12.0);
    if let Some(i) = s.item(d.pr) {
        page = page.child(small(format!("#{} {}", i.pr.number, i.pr.title), k, k.c.text_muted).wrap());
    }
    for (v, what) in [
        (Verdict::Approve, "Approve the PR. A comment is optional."),
        (Verdict::RequestChanges, "Block the merge until the author answers."),
        (Verdict::Comment, "Leave feedback without a verdict."),
    ] {
        let on = d.verdict == v;
        page = page.child(
            row().w_full().min_h(60.0).px(14.0).py(10.0).gap(12.0).center_y().radius(14.0).fill(k.c.layer_01).border(if on { 2.0 } else { 1.0 }, if on { k.c.text_accent } else { k.c.border_weak })
                .role("radio").label(v.label()).checked(on).on_press(move |s: &mut State| if let Some(d) = &mut s.draft { d.verdict = v })
                .child(el().size(22.0, 22.0).radius(11.0).border(if on { 7.0 } else { 1.5 }, if on { k.c.text_accent } else { k.c.border_strong }))
                .child(col().grow(1.0).min_w(0.0).gap(2.0).child(text(v.label()).font(style(k.ty.ui, 16.0, 600.0)).color(k.c.text_strong)).child(small(what, k, k.c.text_muted).wrap())),
        );
    }
    page.child(
        TextArea::new(&d.edit)
            .width(None)
            .rows(5)
            .placeholder(if d.verdict == Verdict::Approve { "Comment (optional)" } else { "What should change?" })
            .on_edit(|s: &mut State| &mut s.draft.as_mut().unwrap().edit)
            .build(k),
    )
}

fn review_bar(s: &State, n: u32, k: &Kit) -> El {
    let empty = s.draft.as_ref().is_none_or(|d| d.verdict != Verdict::Approve && d.edit.text.trim().is_empty());
    col().w_full().gap(6.0)
        .child(Button::new("Continue").variant(ButtonVariant::Contrast).control_size(ControlSize::Large).disabled(empty).on_press(move |s: &mut State| s.push(Screen::Confirm(n))).build(k).w_full())
        .child(small("Nothing is sent until you hold Send on the next screen", k, k.c.text_faint))
}

fn confirm_page(s: &State, n: u32, k: &Kit) -> El {
    let (Some(d), Some(i)) = (&s.draft, s.item(n)) else { return col() };
    let data = s.data.as_ref();
    let (repo, viewer) = (data.map_or("", |d| d.repo.as_str()), data.map_or("", |d| d.snap.viewer.as_str()));
    let mut page = col().w_full().px(16.0).pt(20.0).pb(24.0).gap(16.0);
    match &d.step {
        Step::Sent(m) => {
            return page.child(card(k).padding(18.0).gap(6.0).fill(k.c.success.bg).border(1.0, k.c.success.border).child(text("Sent").font(style(k.ty.ui, 20.0, 700.0)).color(k.c.success.fg)).child(small(m.clone(), k, k.c.text_base).wrap()));
        }
        Step::Failed(e) => {
            page = page.child(card(k).padding(14.0).fill(k.c.danger.bg).border(1.0, k.c.danger.border).child(small(format!("Not sent: {e}"), k, k.c.danger.fg).wrap()));
        }
        _ => {}
    }
    let variant = match d.verdict {
        Verdict::Approve => BadgeVariant::Success,
        Verdict::RequestChanges => BadgeVariant::Danger,
        Verdict::Comment => BadgeVariant::Neutral,
    };
    let comment = d.edit.text.trim();
    page.child(col().gap(4.0).child(text("Send this review?").font(style(k.ty.ui, 26.0, 700.0)).color(k.c.text_strong)).child(small("Nothing has left your phone yet.", k, k.c.text_muted)))
        .child(
            card(k).padding(16.0).gap(12.0)
                .child(row().gap(8.0).center_y().child(Badge::new(d.verdict.label()).variant(variant).build(k)).child(text(format!("#{n}")).font(k.ty.mono).color(k.c.text_muted)))
                .child(text(i.pr.title.clone()).font(style(k.ty.ui, 16.0, 600.0)).color(k.c.text_strong).wrap())
                .child(small(format!("Posted to GitHub on {repo} as {viewer}"), k, k.c.text_muted).wrap())
                .child(rule(k))
                .child(if comment.is_empty() { small("No comment", k, k.c.text_faint) } else { text(comment.to_string()).font(style(k.ty.ui, 15.0, 400.0)).color(k.c.text_base).wrap() }),
        )
        .child(small("The author and other reviewers see it at once. You can't unsend it.", k, k.c.text_muted).wrap())
}

/// Send fires only after a hold: a tap does nothing, so a fast double tap from Review can't send.
fn hold_to_send(k: &Kit) -> El {
    row()
        .key("hold-to-send")
        .w_full()
        .h(52.0)
        .center()
        .radius(12.0)
        .fill(k.c.bg_contrast)
        .press_fill(k.c.success.icon)
        .role("button")
        .label("Hold to send to GitHub")
        .long_press_delay(HOLD)
        .on_long_press(|s: &mut State, _, tx: &mut Tx| {
            tx.haptic(Haptic::Impact(ImpactStrength::Medium));
            s.send();
        })
        .child(text("Hold to send to GitHub").font(style(k.ty.ui, 16.0, 600.0)).color(k.c.text_contrast))
}

fn confirm_bar(s: &State, n: u32, k: &Kit) -> El {
    let step = s.draft.as_ref().map(|d| d.step.clone()).unwrap_or(Step::Edit);
    // A key per step, so the bar swaps instead of morphing one button into the next.
    let key = match step {
        Step::Edit => "edit",
        Step::Sending => "sending",
        Step::Sent(_) => "sent",
        Step::Failed(_) => "failed",
    };
    let bar = match step {
        Step::Sent(_) => Button::new("Done").variant(ButtonVariant::Contrast).control_size(ControlSize::Large).on_press(move |s: &mut State| {
            s.draft = None;
            while s.stack.len() > 1 && s.screen() != Screen::Pr(n) {
                s.stack.pop();
            }
            s.load_detail(n, true);
            s.refresh(false);
        }).build(k).w_full(),
        Step::Sending => Button::new("Sending…").variant(ButtonVariant::Loading).control_size(ControlSize::Large).disabled(true).build(k).w_full(),
        Step::Failed(_) => col().w_full().gap(8.0)
            .child(Button::new("Read the PR again").variant(ButtonVariant::Contrast).control_size(ControlSize::Large).on_press(move |s: &mut State| {
                s.draft = None;
                while s.stack.len() > 1 && s.screen() != Screen::Pr(n) {
                    s.stack.pop();
                }
                s.load_detail(n, true);
            }).build(k).w_full())
            .child(Button::new("Back to edit").variant(ButtonVariant::Ghost).control_size(ControlSize::Large).on_press(|s: &mut State| {
                if let Some(d) = &mut s.draft {
                    d.step = Step::Edit;
                }
                s.back();
            }).build(k).w_full()),
        Step::Edit => col().w_full().gap(8.0)
            .child(hold_to_send(k))
            .child(Button::new("Back to edit").variant(ButtonVariant::Ghost).control_size(ControlSize::Large).on_press(|s: &mut State| s.back()).build(k).w_full()),
    };
    col().w_full().key(format!("confirm-bar-{key}")).child(bar)
}
