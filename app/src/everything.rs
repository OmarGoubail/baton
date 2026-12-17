//! The Everything view's blocks: your workstreams as cards with each stack top-down, and every
//! other group as one card per person, led by the brief's call.

use baton_core::{Ball, Item, Kind};
use rune::{Color, El, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};

use crate::{DraftKind, State, ball_color, dot, small};

/// One block of a group: one of your workstreams, or one person's PRs.
pub fn block(name: Option<&str>, prs: &[&Item], s: &State, k: &Kit) -> El {
    if prs.iter().all(|i| i.kind == Kind::Mine) { workstream_card(name, prs, s, k) } else { review_card(name, prs, s, k) }
}


/// Selection, opening and hover, the same in every style.
fn pick(r: El, num: u32, s: &State, k: &Kit) -> El {
    r.key(format!("pr-{num}"))
        .fill(if s.selected == num { k.c.layer_02 } else { Color::TRANSPARENT })
        .hover_fill(k.c.hover)
        .on_press(move |s: &mut State| s.selected = num)
        .on_double_press(move |s: &mut State| s.open_pr(num))
        .on_hover_change(move |s: &mut State, inside: bool, _: &mut Tx| {
            if inside {
                s.hovered = num;
            } else if s.hovered == num {
                s.hovered = 0;
            }
        })
}

/// Each stack's PRs together, wherever they come in the list, where its first PR comes; a PR
/// with no stack alone.
fn runs<'a>(prs: &[&'a Item]) -> Vec<Vec<&'a Item>> {
    let mut out: Vec<Vec<&Item>> = Vec::new();
    for p in prs {
        let b = p.stack.as_ref().map(|st| st.bottom);
        match out.iter_mut().find(|r| b.is_some() && r[0].stack.as_ref().map(|st| st.bottom) == b) {
            Some(run) => run.push(p),
            None => out.push(vec![p]),
        }
    }
    out
}

fn call(i: &Item, s: &State, k: &Kit) -> El {
    let c = &k.c;
    match s.briefs.get(&i.pr.number).map(|b| b.call.as_str()) {
        Some("approve") => text("Safe to approve").font(k.ty.small_medium).color(c.success.icon),
        Some("skim") => text("Skim it").font(k.ty.small_medium).color(c.warning.icon),
        Some("read") => text("Read it").font(k.ty.small_medium).color(c.danger.icon),
        _ => el(),
    }
}

fn action(i: &Item, s: &State, k: &Kit, strong: bool) -> El {
    let num = i.pr.number;
    if s.sending.contains_key(&num) {
        return crate::home::send_status(s, num, k);
    }
    match i.action.filter(|_| i.ball == Ball::You) {
        Some(a) => Button::new(a.label())
            .variant(if strong { ButtonVariant::Contrast } else { ButtonVariant::Neutral })
            .control_size(ControlSize::Mini)
            .on_press(move |s: &mut State| s.start_draft(num, DraftKind::Action))
            .build(k),
        None => el(),
    }
}

/// A workstream as a card: its name, whether its agent is working, what needs you and what
/// waits, then its PRs, each stack drawn top-down.
fn workstream_card(name: Option<&str>, prs: &[&Item], s: &State, k: &Kit) -> El {
    let c = &k.c;
    let you = prs.iter().filter(|i| i.ball == Ball::You).count();
    let waiting = prs.iter().filter(|i| i.ball == Ball::Below).count();
    let agent = prs.iter().find_map(|i| i.thread.as_ref());
    let mut summary = Vec::new();
    if you > 0 {
        summary.push(format!("{you} needs you"));
    }
    if waiting > 0 {
        summary.push(format!("{waiting} waiting below"));
    }
    let ready = prs.iter().filter(|i| i.ball == Ball::Ready).count();
    if ready > 0 {
        summary.push(format!("{ready} ready"));
    }
    let agent_el = match agent {
        Some(t) if t.running() => row().gap(5.0).center_y().child(dot(ball_color(Ball::Agent, k))).child(small("agent working", k, ball_color(Ball::Agent, k))),
        Some(_) => row().gap(5.0).center_y().child(dot(c.text_faint)).child(small("agent idle", k, c.text_faint)),
        None => el(),
    };
    let tint = prs.iter().any(|i| i.ball == Ball::You);
    let mut card = col().w_full().radius(k.radius.lg).fill(c.layer_01).border(1.0, if tint { c.warning.border } else { c.border_weak }).padding(6.0).gap(4.0)
        .child(row().w_full().px(8.0).py(6.0).gap(10.0).center_y()
            .child(text(name.unwrap_or("Stack").to_string()).font(k.ty.ui_medium).color(c.text_strong).truncate().shrink())
            .child(agent_el)
            .child(el().grow(1.0))
            .child(small(summary.join(" · "), k, if you > 0 { c.warning.icon } else { c.text_muted }))
            .child(crate::home::open_in_amp(prs, k)));
    // A rule between stacks, and between a stack and the PRs around it, so each reads as one.
    let mut last_stack = false;
    for (n, run) in runs(prs).into_iter().enumerate() {
        let is_stack = run.len() > 1;
        if n > 0 && (is_stack || last_stack) {
            card = card.child(el().w_full().h(1.0).my(4.0).fill(c.border_weak));
        }
        last_stack = is_stack;
        card = card.child(if is_stack { stack(&run, s, k) } else { full_row(run[0], s, k) });
    }
    card
}

/// One line of a stack drawn as a tree: the PR, the lane its dot sits in, the lanes whose rails
/// pass by it, and the lanes of branches that end here because they sit on it.
struct Line<'a> {
    item: &'a Item,
    lane: usize,
    through: Vec<usize>,
    joins: Vec<usize>,
}

/// A stack as a tree, top first, as `gt log` draws it: a PR's first branch stays in its lane, and
/// every other branch that sits on it gets a lane to the right that joins back in at its row.
fn tree<'a>(run: &[&'a Item]) -> (Vec<Line<'a>>, usize) {
    let parent = |i: &Item| run.iter().find(|p| p.pr.head == i.pr.base && p.pr.number != i.pr.number).map(|p| p.pr.number);
    let kids = |n: u32| {
        let mut v: Vec<&'a Item> = run.iter().copied().filter(|i| parent(i) == Some(n)).collect();
        v.sort_by_key(|i| i.pr.number);
        v
    };
    fn emit<'a>(n: &'a Item, lane: usize, next: &mut usize, active: &mut Vec<usize>, out: &mut Vec<Line<'a>>, kids: &dyn Fn(u32) -> Vec<&'a Item>, depth: usize) {
        let ks = if depth > 50 { Vec::new() } else { kids(n.pr.number) };
        let mut joins = Vec::new();
        for k in ks.iter().skip(1) {
            let l = *next;
            *next += 1;
            emit(k, l, next, active, out, kids, depth + 1);
            joins.push(l);
        }
        if let Some(k) = ks.first() {
            emit(k, lane, next, active, out, kids, depth + 1);
        }
        active.retain(|l| !joins.contains(l) && *l != lane);
        out.push(Line { item: n, lane, through: active.clone(), joins });
        active.push(lane);
    }
    let mut out = Vec::new();
    let mut next = 0;
    let mut active = Vec::new();
    for root in run.iter().copied().filter(|i| parent(i).is_none()) {
        let l = next;
        next += 1;
        emit(root, l, &mut next, &mut active, &mut out, &kids, 0);
    }
    (out, next.max(1))
}

/// Each stack top first, as the tree draws it, so J / K walks it in the order it shows.
pub fn stack_order(prs: Vec<&Item>) -> Vec<&Item> {
    runs(&prs).into_iter().flat_map(|r| if r.len() > 1 { tree(&r).0.into_iter().map(|l| l.item).collect() } else { r }).collect()
}

/// A stack as rows joined by rails, top first, with the branch it merges into as the last stop.
/// Where a stack splits, each branch has its own rail and joins the PR it sits on.
fn stack(run: &[&Item], s: &State, k: &Kit) -> El {
    let c = &k.c;
    let base = run.iter().min_by_key(|i| i.stack.as_ref().map_or(0, |st| st.pos)).map_or(String::new(), |i| i.pr.base.clone());
    let (lines, width) = tree(run);
    // A branched stack has no single length, so its PRs show only how high they sit.
    let branched = width > 1;
    let ink = c.border_strong;
    let fill = |on: bool| if on { ink } else { Color::TRANSPARENT };
    // One lane's cell: a line above, the middle (dot, crossing or bend), a line below.
    let cell = |up: bool, down: bool, left: bool, right: bool, mid: El| {
        col().w(16.0).h_full().items_center()
            .child(el().w(2.0).grow(1.0).fill(fill(up)))
            .child(row().w_full().h(8.0).center_y()
                .child(el().grow(1.0).h(2.0).fill(fill(left)))
                .child(row().w(8.0).h(8.0).center().child(mid))
                .child(el().grow(1.0).h(2.0).fill(fill(right))))
            .child(el().w(2.0).grow(1.0).fill(fill(down)))
    };
    let mut body = col().w_full();
    for (n, l) in lines.iter().enumerate() {
        let i = l.item;
        let far = l.joins.iter().copied().max().unwrap_or(l.lane);
        let has_kid = n > 0 && lines[..n].iter().any(|x| x.lane == l.lane);
        let mut rail = row().h_full();
        for lane in 0..width {
            let through = l.through.contains(&lane);
            let joins = l.joins.contains(&lane);
            let across = lane > l.lane && lane < far;
            rail = rail.child(if lane == l.lane {
                cell(has_kid, true, false, far > l.lane, dot(ball_color(i.ball, k)))
            } else if joins {
                cell(true, through, true, lane < far, el().w(8.0).h(2.0).fill(ink))
            } else if through {
                cell(true, true, across, across, el().w(2.0).h_full().fill(ink))
            } else {
                cell(false, false, across, across, if across { el().w(8.0).h(2.0).fill(ink) } else { el() })
            });
        }
        let blocker = i.ball == Ball::You;
        let pos = i.stack.as_ref().map_or(String::new(), |st| if branched { st.pos.to_string() } else { format!("{}/{}", st.pos, st.len) });
        let mut r = row().w_full().h(34.0).px(10.0).gap(10.0).center_y().radius(k.radius.md)
            .child(rail)
            .child(text(pos).font(k.ty.mono).color(c.text_faint).w(30.0))
            .child(text(format!("#{}", i.pr.number)).font(k.ty.mono).color(c.text_muted))
            .child(text(i.pr.title.clone()).font(if blocker { k.ty.ui_medium } else { k.ty.ui }).color(if i.ball == Ball::Below { c.text_muted } else { c.text_base }).truncate().shrink().grow(1.0))
            .child(call(i, s, k))
            .child(own_state(i, k))
            .child(text(i.why.clone()).font(k.ty.small_medium).color(ball_color(i.ball, k)).truncate().shrink())
            .child(action(i, s, k, true));
        r = pick(r, i.pr.number, s, k);
        if blocker && s.selected != i.pr.number {
            r = r.fill(c.warning.bg);
        }
        body = body.child(r);
    }
    let mut rail = row().h_full();
    for lane in 0..width {
        rail = rail.child(if lane == 0 { cell(true, false, false, false, el().size(10.0, 10.0).radius(2.0).fill(c.text_faint)) } else { el().w(16.0) });
    }
    body.child(row().w_full().h(24.0).px(10.0).gap(10.0).center_y()
        .child(rail)
        .child(el().w(30.0))
        .child(small(format!("merges into {base}"), k, c.text_faint))
        .child(el().grow(1.0))
        .child({
            let n = run.iter().min_by_key(|i| i.stack.as_ref().map_or(0, |st| st.pos)).map_or(0, |i| i.pr.number);
            Button::new("Copy stack").variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).help("Copy every PR in this stack for Slack (⌘⇧C)").on_press(move |s: &mut State, tx: &mut Tx| s.copy_stack(n, tx)).build(k)
        }))
}

/// A speech bubble: review comments wait on you.
static COMMENT: rune::Icon = rune::Icon {
    name: "baton-comment",
    view: 16.0,
    body: r#"<path d="M2.5 3.5H13.5V10.5H7L4.5 13V10.5H2.5V3.5Z" stroke="currentColor" stroke-linejoin="round"/>"#,
};
/// An arrow turning back: a reviewer sent it back with changes requested.
static RETURNED: rune::Icon = rune::Icon {
    name: "baton-returned",
    view: 16.0,
    body: r#"<path d="M6 3.5L3 6.5L6 9.5M3 6.5H10A3.5 3.5 0 0 1 10 13.5H7" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
/// A house: back to Everything.
pub static HOME: rune::Icon = rune::Icon {
    name: "baton-home",
    view: 16.0,
    body: r#"<path d="M2.5 7.5L8 2.5L13.5 7.5M4 6.5V13.5H12V6.5M6.75 13.5V10H9.25V13.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

/// A PR's own state as icons, for rows whose line says only where it waits (a stacked PR
/// above the bottom, or a draft): approved or sent back, CI, conflicts, comments waiting on
/// you. Hovering one names it.
pub fn own_state(i: &Item, k: &Kit) -> El {
    use rune_kit::glyphs;
    let c = &k.c;
    if !matches!(i.ball, Ball::Below | Ball::Draft) {
        return el();
    }
    let p = &i.pr;
    let mut marks: Vec<(&'static rune::Icon, Color, String)> = Vec::new();
    if !p.changes_by.is_empty() {
        marks.push((&RETURNED, c.danger.icon, format!("{} requested changes", p.changes_by.join(", "))));
    } else if p.review_decision == "APPROVED" {
        marks.push((&glyphs::CIRCLE_CHECK, c.success.icon, "Approved".into()));
    }
    match p.checks.as_str() {
        "FAILURE" | "ERROR" => marks.push((&glyphs::CIRCLE_X, c.danger.icon, "CI failing".into())),
        "PENDING" | "EXPECTED" => marks.push((&glyphs::CLOCK, c.text_faint, "CI running".into())),
        _ => {}
    }
    if p.mergeable == "CONFLICTING" {
        marks.push((&glyphs::WARNING, c.warning.icon, format!("Conflicts with {}", p.base)));
    }
    if p.waiting_threads > 0 {
        marks.push((&COMMENT, c.warning.icon, "Review comments wait on you".into()));
    }
    let mut r = row().gap(6.0).center_y();
    for (ic, col_, what) in marks {
        r = r.child(rune::icon(ic, 14.0).color(col_).help(what));
    }
    r
}

/// One PR as a full row: title, the brief's call, why in its ball's colour, its action.
fn full_row(i: &Item, s: &State, k: &Kit) -> El {
    let c = &k.c;
    let blocker = i.ball == Ball::You;
    let mut r = row().w_full().h(36.0).px(10.0).gap(10.0).center_y().radius(k.radius.md)
        .child(dot(ball_color(i.ball, k)))
        .child(text(format!("#{}", i.pr.number)).font(k.ty.mono).color(c.text_muted))
        .child(text(i.pr.title.clone()).font(if blocker { k.ty.ui_medium } else { k.ty.ui }).color(c.text_base).truncate().shrink().grow(1.0))
        .child(call(i, s, k))
        .child(own_state(i, k))
        .child(text(i.why.clone()).font(k.ty.small_medium).color(ball_color(i.ball, k)).truncate().shrink())
        .child(action(i, s, k, true));
    r = pick(r, i.pr.number, s, k);
    if blocker && s.selected != i.pr.number {
        r = r.fill(c.warning.bg);
    }
    r
}

fn avatar(login: &str, k: &Kit) -> El {
    let h = login.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    row().size(22.0, 22.0).radius(11.0).center().fill(rune::oklch(0.55, 0.1, (h % 360) as f32))
        .child(text(login.chars().next().unwrap_or('?').to_uppercase().to_string()).font(k.ty.small_medium).color(Color::WHITE))
}

/// Someone else's PRs as one card per person. Each row leads with the brief's call as a badge,
/// so "Safe to approve" stands out across the list, and the row you're on opens the brief's
/// first sentence under it.
fn review_card(name: Option<&str>, prs: &[&Item], s: &State, k: &Kit) -> El {
    let c = &k.c;
    let who = name.unwrap_or("");
    let safe = prs.iter().filter(|i| s.briefs.get(&i.pr.number).is_some_and(|b| b.call == "approve")).count();
    let mut card = col().w_full().radius(k.radius.lg).fill(c.layer_01).border(1.0, c.border_weak).padding(6.0).gap(2.0)
        .child(row().w_full().px(8.0).py(6.0).gap(10.0).center_y()
            .child(avatar(who, k))
            .child(text(who.to_string()).font(k.ty.ui_medium).color(c.text_strong))
            .child(small(format!("{} open", prs.len()), k, c.text_faint))
            .child(el().grow(1.0))
            .child(if safe > 0 { small(format!("{safe} safe to approve"), k, c.success.icon) } else { el() }));
    for i in prs {
        let (label, col_) = match s.briefs.get(&i.pr.number).map(|b| b.call.as_str()) {
            Some("approve") => ("Safe", c.success.icon),
            Some("skim") => ("Skim", c.warning.icon),
            Some("read") => ("Read", c.danger.icon),
            _ if i.pr.draft => ("Draft", c.text_faint),
            _ => ("No brief", c.text_faint),
        };
        let called = matches!(label, "Safe" | "Skim" | "Read");
        let badge = row().w(72.0).child(if called {
            row().h(20.0).px(8.0).radius(10.0).center_y().border(1.0, col_).child(text(label).font(k.ty.small_medium).color(col_))
        } else {
            row().px(9.0).child(small(label, k, c.text_faint))
        });
        let on = s.selected == i.pr.number;
        let stack = i.stack.as_ref().map_or(String::new(), |st| format!("{}/{}", st.pos, st.len));
        let line = row().w_full().h(32.0).gap(10.0).center_y()
            .child(badge)
            .child(text(format!("#{}", i.pr.number)).font(k.ty.mono).color(c.text_muted))
            .child(text(i.pr.title.clone()).font(k.ty.ui).color(c.text_base).truncate().shrink().grow(1.0))
            .child(text(stack).font(k.ty.mono).color(c.text_faint))
            .child(text(format!("+{} −{}", i.pr.additions, i.pr.deletions)).font(k.ty.mono).color(c.text_faint))
            .child(text(i.why.clone()).font(k.ty.small_medium).color(ball_color(i.ball, k)).truncate().shrink());
        let mut body = col().w_full().px(10.0).radius(k.radius.md).child(line);
        if on {
            if let Some(b) = s.briefs.get(&i.pr.number) {
                let first = b.summary.split(". ").next().unwrap_or(&b.summary).trim_end_matches('.').to_string();
                body = body.child(row().w_full().pl(82.0).pb(8.0).child(text(format!("{first}.")).font(k.ty.text_small).color(c.text_muted).wrap()));
            }
        }
        card = card.child(pick(body, i.pr.number, s, k));
    }
    card
}
