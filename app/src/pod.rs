//! A section: every open PR by its people, each with its AI brief.

use baton_core::{Ball, Item};
use rune::{Color, El, Tx, col, el, oklch, row, text};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, Kit};

use crate::{State, pod_color, small};

fn read_minutes(i: &Item) -> u32 {
    ((i.pr.additions + i.pr.deletions) / 40).max(2)
}

fn avatar(name: &str, k: &Kit) -> El {
    let hue = name.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32)) % 360;
    let initial = name.chars().next().unwrap_or('?').to_ascii_uppercase().to_string();
    row().size(22.0, 22.0).radius(11.0).center().fill(oklch(0.6, 0.11, hue as f32)).child(text(initial).font(k.ty.small_medium).color(Color::WHITE))
}

fn status(i: &Item, k: &Kit) -> El {
    match i.ball {
        Ball::Draft => Badge::new("Draft").variant(BadgeVariant::Subtle).build(k),
        Ball::Ready => Badge::new("Approved").variant(BadgeVariant::Success).build(k),
        Ball::You => Badge::new("Asked you").variant(BadgeVariant::Warning).build(k),
        _ => Badge::new("Needs review").variant(BadgeVariant::Neutral).build(k),
    }
}

fn pr_row(i: &Item, s: &State, k: &Kit) -> El {
    let c = &k.c;
    let num = i.pr.number;
    let brief = match s.briefs.get(&num) {
        Some(b) if b.call == "approve" => row().gap(5.0).center_y().child(crate::dot(c.success.icon)).child(text("Safe to approve").font(k.ty.small_medium).color(c.success.icon)),
        Some(b) => row().gap(5.0).center_y().child(crate::dot(pod_color())).child(text(format!("Brief · {} to look at", b.looks.len())).font(k.ty.small_medium).color(pod_color())),
        None if i.pr.draft => small("No brief for drafts", k, c.text_faint),
        None => small("Brief writing…", k, c.text_faint),
    };
    row()
        .key(format!("pr-{num}"))
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(k.radius.md)
        .fill(if s.pod_selected == num { c.layer_02 } else { Color::TRANSPARENT })
        .hover_fill(c.hover)
        .on_press(move |s: &mut State| s.pod_selected = num)
        .on_double_press(move |s: &mut State| s.open_pr(num))
        .on_hover_change(move |s: &mut State, inside: bool, _: &mut Tx| {
            if inside {
                s.hovered = num;
            } else if s.hovered == num {
                s.hovered = 0;
            }
        })
        .child(text(format!("#{num}")).font(k.ty.mono).color(c.text_muted))
        .child(text(i.pr.title.clone()).font(k.ty.ui).color(if i.pr.draft { c.text_muted } else { c.text_base }).truncate().shrink().grow(1.0))
        .child(small(format!("+{} −{}", i.pr.additions, i.pr.deletions), k, c.text_faint).w(84.0))
        .child(small(format!("{} min", read_minutes(i)), k, c.text_faint).w(46.0))
        .child(row().w(150.0).child(brief))
        .child(row().w(104.0).child(status(i, k)))
}

fn inspector(s: &State, k: &Kit) -> El {
    let c = &k.c;
    let section = |t: &str| small(t.to_owned(), k, c.text_faint);
    let Some(i) = s.item(s.pod_selected) else {
        return col().w(360.0).h_full().fill(c.bg_deep);
    };
    let num = i.pr.number;
    let mut brief = col().gap(10.0);
    match s.briefs.get(&num) {
        Some(b) => {
            brief = brief.child(crate::home::call_view(b, k)).child(text(b.summary.clone()).font(k.ty.ui).color(c.text_base).wrap());
            let mut list = col().gap(8.0);
            for (n, l) in b.looks.iter().enumerate() {
                let file = l.path.rsplit('/').next().unwrap_or(&l.path).to_string();
                list = list.child(
                    row().gap(8.0)
                        .child(text(format!("{}", n + 1)).font(k.ty.small_medium).color(pod_color()).w(10.0))
                        .child(col().gap(2.0).shrink().child(text(format!("{file}:{}", l.line)).font(k.ty.mono).color(c.text_muted)).child(small(l.note.clone(), k, c.text_base).wrap())),
                );
            }
            if b.looks.is_empty() {
                list = list.child(small("Nothing stood out.", k, c.text_muted));
            }
            brief = brief.child(section("WHAT TO LOOK AT")).child(list);
        }
        None => brief = brief.child(small("The brief agent reads the diff and the code around it, then writes this. It runs once per pushed commit.", k, c.text_muted).wrap()),
    }
    let url = i.pr.url.clone();
    col()
        .w(360.0)
        .h_full()
        .padding(20.0)
        .gap(16.0)
        .fill(c.bg_deep)
        .border_sides([0.0, 0.0, 0.0, 1.0], c.border_weak)
        .child(
            col().gap(6.0)
                .child(row().gap(8.0).center_y().child(avatar(&i.pr.author, k)).child(small(format!("{} · #{num}", i.pr.author), k, c.text_muted)))
                .child(text(i.pr.title.clone()).font(k.ty.body_medium).color(c.text_strong).wrap()),
        )
        .child(col().gap(8.0).padding(12.0).radius(k.radius.md).fill(c.layer_01).border(1.0, c.border_weak).child(section("AI BRIEF")).child(brief))
        .child(
            col().gap(8.0)
                .child(Button::new("Open PR page").variant(ButtonVariant::Contrast).shortcut("↵").on_press(move |s: &mut State| s.open_pr(num)).build(k).w_full())
                .child(row().w_full().gap(8.0)
                    .child(Button::new("Open on GitHub").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |_: &mut State| baton_core::act::open(&url)).build(k).grow(1.0))
                    .child(Button::new("Copy").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).shortcut("⌘C").on_press(move |s: &mut State, tx: &mut Tx| s.copy_pr(num, tx)).build(k).grow(1.0))),
        )
}

pub fn view(s: &State, k: &Kit) -> El {
    let c = &k.c;
    let pod = s.pod();
    let sec = s.current_section();
    let people: Vec<String> = sec.map(|x| x.members.iter().filter(|m| !m.eq_ignore_ascii_case(&s.snap.viewer)).cloned().collect()).unwrap_or_default();
    let mut members = col().gap(20.0);
    for m in &people {
        let prs: Vec<&&Item> = pod.iter().filter(|i| i.pr.author.eq_ignore_ascii_case(m)).collect();
        let mut body = col().gap(1.0);
        for p in &prs {
            body = body.child(pr_row(p, s, k));
        }
        if prs.is_empty() {
            body = body.child(small("No open PRs", k, c.text_faint).px(10.0).py(6.0));
        }
        members = members.child(
            col().w_full().gap(6.0)
                .child(row().gap(10.0).center_y().px(10.0).child(avatar(m, k)).child(text(m.clone()).font(k.ty.ui_medium).color(c.text_strong)).child(small(format!("{} open", prs.len()), k, c.text_faint)))
                .child(body),
        );
    }
    let briefed = pod.iter().filter(|i| s.briefs.contains_key(&i.pr.number)).count();
    let content = col()
        .w_full()
        .padding(28.0)
        .gap(26.0)
        .child(
            col().gap(6.0)
                .child(
                    row().gap(10.0).center_y()
                        .child(text(sec.map_or("Section".to_string(), |x| x.name.clone())).font(k.ty.body_medium).color(c.text_strong))
                        .child(Badge::new(format!("{} people", people.len())).variant(BadgeVariant::Subtle).build(k))
                        .child(Button::new("Edit").variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).on_press(|s: &mut State| s.open_settings(2)).build(k))
                        .child(el().grow(1.0))
                        .child(small(format!("{} open · {briefed} briefed", pod.len()), k, c.text_faint)),
                )
                .child(small("Read the brief; open the diff where it points. J / K move, ↵ opens.", k, c.text_muted)),
        )
        .child(members);
    row()
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .child(col().grow(1.0).h_full().min_w(0.0).min_h(0.0).child(crate::home::kept_scroll(content, s)))
        .child(inspector(s, k))
}
