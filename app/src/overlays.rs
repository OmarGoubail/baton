//! The floating panes: Space peeks at the selected PR in the centre of the window, and ? shows
//! every key the current screen takes.

use rune::{El, col, el, row, text};
use rune_kit::{Dialog, Kit, Markdown, TextInput};

use crate::{Screen, State, ball_color, home};

/// The selected PR's brief, description and thread, large enough to read properly.
pub fn peek(s: &State, k: &Kit, win: [f32; 2], layer: &mut Vec<El>) {
    let c = &k.c;
    let num = if s.screen == Screen::Pod { s.pod_selected } else { s.selected };
    let Some(i) = s.item(num) else { return };
    let brief = match s.briefs.get(&num) {
        Some(b) => {
            let mut looks = col().gap(14.0);
            for (n, l) in b.looks.iter().enumerate() {
                looks = looks.child(
                    row().w_full().gap(12.0)
                        .child(row().size(22.0, 22.0).radius(11.0).center().fill(c.layer_03).child(text(format!("{}", n + 1)).font(k.ty.small_medium).color(c.text_strong)))
                        .child(col().grow(1.0).shrink().gap(4.0)
                            .child(text(format!("{}:{}", l.path, l.line)).font(k.ty.mono).color(c.text_muted).truncate())
                            .child(text(l.note.clone()).font(k.ty.body).color(c.text_base).wrap())),
                );
            }
            col().w_full().gap(14.0)
                .child(home::call_view(b, k))
                .child(text(b.summary.clone()).font(k.ty.body).color(c.text_strong).wrap())
                .child(if b.looks.is_empty() { el() } else { col().w_full().gap(12.0).child(label("Worth a look", k)).child(looks) })
        }
        None => text("No brief for this commit yet.").font(k.ty.ui).color(c.text_muted),
    };
    let body = if i.pr.body.trim().is_empty() { "_No description._".to_string() } else { i.pr.body.clone() };
    let images = s.images.clone();
    let md = Markdown::new(body).images(move |src| images.get(src).cloned()).on_link(|_: &mut State, url: &str| baton_core::act::open(url)).build(k);
    let content = col().w_full().gap(22.0)
        .child(col().gap(6.0)
            .child(text(format!("#{num} · {} · +{} −{} · {} files", i.pr.author, i.pr.additions, i.pr.deletions, i.pr.files)).font(k.ty.mono).color(c.text_muted))
            .child(text(i.why.clone()).font(k.ty.ui_medium).color(ball_color(i.ball, k))))
        .child(col().w_full().gap(12.0).padding(18.0).radius(k.radius.lg).fill(c.layer_01).border(1.0, c.border_weak).child(label("AI brief", k)).child(brief))
        .child(col().w_full().gap(10.0).child(label("Thread", k)).child(home::thread_link(i, k)))
        .child(col().w_full().gap(10.0).child(label("Description", k)).child(md));
    let footer = row().w_full().gap(14.0).center_y()
        .child(hint("J / K", "next PR", k))
        .child(hint("↵", "open", k))
        .child(hint("Space / Esc", "close", k));
    Dialog::new("peek", i.pr.title.clone())
        .open(true)
        .width((win[0] * 0.7).clamp(560.0, 1000.0))
        .height((win[1] * 0.84).max(400.0))
        .body_padded(true)
        .body_scrollable(true)
        .child(content)
        .footer(footer)
        .on_close(|s: &mut State| s.peek = false)
        .build(k, layer);
}

/// ⌘K: find any PR by number, title, author or branch, or paste a link to one.
pub fn palette(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let c = &k.c;
    let Some((edit, pick)) = &s.palette else { return };
    let input = TextInput::new(edit)
        .placeholder("PR number, title, author, or a GitHub link")
        .width(None)
        .on_edit_opt(|s: &mut State| s.palette.as_mut().map(|p| &mut p.0))
        .build(k);
    let hits = s.palette_hits();
    let mut list = col().w_full().gap(2.0);
    for (n, i) in hits.iter().enumerate() {
        let num = i.pr.number;
        list = list.child(
            row().w_full().h(34.0).px(10.0).gap(10.0).center_y().radius(k.radius.md)
                .fill(if n == *pick { c.layer_02 } else { rune::Color::TRANSPARENT })
                .hover_fill(c.hover)
                .on_press(move |s: &mut State| s.find_pr(num))
                .child(crate::dot(ball_color(i.ball, k)))
                .child(text(format!("#{num}")).font(k.ty.mono).color(c.text_muted))
                .child(text(i.pr.title.clone()).font(k.ty.ui).color(c.text_base).truncate().shrink().grow(1.0))
                .child(text(i.pr.author.clone()).font(k.ty.text_small).color(c.text_faint)),
        );
    }
    let typed = crate::pr_number(edit.text.trim());
    if hits.is_empty() {
        list = list.child(text(match typed {
            Some(n) => format!("#{n} isn't tracked. ↵ fetches it from GitHub."),
            None => "No PR matches.".to_string(),
        }).font(k.ty.ui).color(c.text_muted).px(10.0).py(8.0));
    }
    let footer = row().w_full().gap(14.0).center_y()
        .child(hint("↑ / ↓", "pick", k))
        .child(hint("↵", "open", k))
        .child(hint("Esc", "close", k));
    Dialog::new("palette", "Find a PR")
        .open(true)
        .width(640.0)
        .fit()
        .body_padded(true)
        .child(col().w_full().gap(10.0).child(input).child(list))
        .footer(footer)
        .on_close(|s: &mut State| s.palette = None)
        .build(k, layer);
}

/// Every key the current screen takes, grouped.
pub fn help(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let c = &k.c;
    let mut groups = col().w_full().gap(22.0);
    for (title, keys) in shortcuts(s.screen) {
        let mut list = col().w_full().gap(2.0);
        for (key, what) in keys {
            list = list.child(
                row().w_full().h(28.0).gap(14.0).center_y()
                    .child(row().w(130.0).child(home::key_hint(*key, k)))
                    .child(text(*what).font(k.ty.ui).color(c.text_base).truncate().shrink()),
            );
        }
        groups = groups.child(col().w_full().gap(8.0).child(label(title, k)).child(list));
    }
    Dialog::new("help", "Keys")
        .description("What this screen takes. Hold ⌘ to see the sidebar's shortcuts.")
        .open(true)
        .width(620.0)
        .fit()
        .body_padded(true)
        .body_scrollable(true)
        .child(groups)
        .on_close(|s: &mut State| s.help = false)
        .build(k, layer);
}

fn label(t: &str, k: &Kit) -> El {
    text(t.to_uppercase()).font(k.ty.small_medium).color(k.c.text_faint)
}

fn hint(key: &str, what: &str, k: &Kit) -> El {
    row().gap(6.0).center_y().child(home::key_hint(key, k)).child(text(what.to_owned()).font(k.ty.text_small).color(k.c.text_muted))
}

type Group = (&'static str, &'static [(&'static str, &'static str)]);

const GLOBAL: Group = ("Anywhere", &[
    ("⌘1 – ⌘5", "Everything, Your move, Waiting, Agents, Ready"),
    ("⌘6 – ⌘9", "Your sections"),
    ("⌘ letter", "A workstream (hold ⌘ to see letters)"),
    ("⌘,", "Settings"),
    ("⌘R", "Sync now"),
    ("⌘= ⌘- ⌘0", "Zoom in, out, reset"),
    ("Esc / mouse ◀ ▶", "Back, forward"),
    ("?", "This list"),
]);

const LIST: Group = ("Lists", &[
    ("J / K", "Next, previous PR"),
    ("Space", "Peek: brief and description in a floating pane"),
    ("↵ / double-click", "Open the PR"),
    ("D", "Draft the PR's next action"),
    ("⌘↵", "Send the draft"),
    ("Esc", "Discard the draft"),
]);

const PR: &[Group] = &[
    ("Reading", &[
        ("I", "Show or hide the description"),
        ("J / K", "Next, previous hunk (J leaves the description)"),
        ("] / [", "Next, previous file"),
        ("↑ ↓, ⇧↑ ⇧↓", "Move the line cursor, extend the pick"),
        ("Space", "Pick the cursor line"),
        ("T", "Files as a tree or a list"),
        ("W", "Wrap long lines or scroll sideways"),
        ("⇧C / ⇧B", "Show comments, include bots"),
    ]),
    ("Understanding", &[
        ("⌘L", "Ask about the picked lines, the file, or the PR"),
        ("1 – 3", "Jump to the brief's places to look"),
        ("Esc", "Close Ask"),
    ]),
    ("Reviewing", &[
        ("C", "Comment on the picked lines"),
        ("R", "Review with a comment"),
        ("A", "Approve"),
        ("N", "Request changes"),
        ("⌘↵", "Send"),
        ("Esc", "Discard the draft, or go back"),
    ]),
];

fn shortcuts(screen: Screen) -> Vec<Group> {
    match screen {
        Screen::Pr => PR.iter().copied().chain([GLOBAL]).collect(),
        Screen::Settings => vec![GLOBAL],
        Screen::Home | Screen::Pod => vec![LIST, GLOBAL],
    }
}
