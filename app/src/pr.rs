//! The PR page: files on the left (a compact tree, or a flat list), the diff with the brief's
//! notes and review comments under their lines, an optional description, and a side panel
//! with status, the brief, checks, reviewers, labels, the stack and the agent thread.

use baton_core::{Ball, Brief, Comment, Item, Kind};
use rune::{Color, El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::diff::{Annotation, DiffLook, DiffMode, DiffState, DiffView, FoldRow, LineRange, LineRef, Side, parse};
use rune_kit::{Badge, BadgeVariant, Button, ButtonVariant, ControlSize, FileNode, FileTree, IconButton, IconButtonVariant, Kit, Markdown, SegmentedControl, Slider, Spinner, TextArea, TextInput, Tree, TreeItem, TreeModel};
use baton_core::ask::Scope;
use baton_core::detail::Place;

use crate::{DraftKind, State, ball_color, dot, pod_color, small};

/// A changed file in the tree: its index in the diff, lines added and removed, and brief notes.
#[derive(Clone, Copy)]
pub struct FileRow {
    pub idx: usize,
    pub added: u32,
    pub removed: u32,
    pub looks: usize,
}

/// The PR's diff, from the database, in the mode you last picked.
pub fn diff_state(i: &Item) -> DiffState {
    let mut d = DiffState::new(parse(&baton_core::diff(&i.pr).unwrap_or_default()));
    if baton_core::db::setting("diff_mode").as_deref() == Some("split") {
        d.set_mode(DiffMode::Split);
    }
    d.set_wrap(baton_core::db::setting("wrap").as_deref() == Some("wrap"));
    d
}

/// The tree of the diff's files, folder chains compacted, all open.
pub fn file_tree(d: &DiffState) -> TreeModel<FileNode<FileRow>> {
    let rows = d.files().iter().enumerate().map(|(idx, f)| {
        let looks = d.annotations().iter().filter(|a| a.file == idx && a.id.starts_with("look-")).count();
        (f.path().to_string(), FileRow { idx, added: f.additions() as u32, removed: f.deletions() as u32, looks })
    });
    let mut m = FileTree::new().build(rows);
    m.expand_all();
    m
}

pub fn is_bot(login: &str) -> bool {
    login.ends_with("[bot]") || login == "coderabbitai" || login.ends_with("-bot")
}

/// The brief's looks and the top comment of each review thread, as notes under their lines.
pub fn annotations(d: &DiffState, brief: Option<&Brief>, comments: &[Comment], show_comments: bool, show_bots: bool) -> Vec<Annotation> {
    let find = |path: &str| d.file_index(path).or_else(|| d.files().iter().position(|f| f.path().ends_with(path) || path.ends_with(f.path())));
    let mut out = Vec::new();
    for (n, l) in brief.map(|b| b.looks.as_slice()).unwrap_or_default().iter().enumerate() {
        if let Some(f) = find(&l.path) {
            out.push(Annotation::new(f, LineRef::new(Side::New, l.line), format!("look-{n}")));
        }
    }
    if show_comments {
        // A thread shows when a person wrote in it, even one a bot started.
        for c in comments.iter().filter(|c| c.reply_to == 0 && c.line > 0 && (show_bots || human_thread(c, comments))) {
            if let Some(f) = find(&c.path) {
                out.push(Annotation::new(f, LineRef::new(Side::New, c.line), format!("c-{}", c.id)));
            }
        }
        // An outdated thread has no line in this diff, so it shows at the top of its file.
        for c in comments.iter().filter(|c| c.reply_to == 0 && c.line == 0 && (show_bots || human_thread(c, comments))) {
            if let Some((f, at)) = file_top(d, &c.path) {
                out.push(Annotation::new(f, at, format!("o-{}", c.id)));
            }
        }
    }
    out
}

/// The first line a file shows in the diff, where its outdated threads go.
pub fn file_top(d: &DiffState, path: &str) -> Option<(usize, LineRef)> {
    let f = d.file_index(path).or_else(|| d.files().iter().position(|x| x.path().ends_with(path) || path.ends_with(x.path())))?;
    let h = d.files()[f].hunks.first()?;
    let at = if h.new_count > 0 { LineRef::new(Side::New, h.new_start.max(1)) } else { LineRef::new(Side::Old, h.old_start.max(1)) };
    Some((f, at))
}

/// A comment's text without bot boilerplate: HTML comments and `<details>` blocks go, and long
/// bodies stop after about 700 characters.
fn clean(body: &str) -> String {
    let mut s = body.to_string();
    for (open, close) in [("<!--", "-->"), ("<details>", "</details>")] {
        while let Some(a) = s.find(open) {
            let Some(b) = s[a..].find(close) else { break };
            s.replace_range(a..a + b + close.len(), "");
        }
    }
    s.trim().to_string()
}

/// How much of a long comment shows before "Show all".
const FOLD: usize = 1500;

/// A comment's text in full. A very long one (a bot report) shows its first paragraphs and a
/// Show all button; nothing is ever cut without a way to read the rest.
fn comment_md(s: &State, id: u64, body: &str, k: &Kit) -> El {
    let text = clean(body);
    let long = text.len() > FOLD + 300;
    let open = s.expanded.contains(&id);
    let shown = if long && !open {
        // Cut at a paragraph break, so Markdown such as a code block isn't split mid-way.
        let mut end = FOLD;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let cut = text[..end].rfind("\n\n").filter(|i| *i > FOLD / 3).unwrap_or(end);
        text[..cut].trim_end().to_string()
    } else {
        text.clone()
    };
    let mut out = col().w_full().gap(6.0).child(Markdown::new(shown).build(k));
    if long {
        let more = text.lines().count().saturating_sub(text[..text.len().min(FOLD)].lines().count());
        let label = if open { "Show less".to_string() } else { format!("Show all · {more} more lines") };
        out = out.child(row().child(Button::new(label).variant(ButtonVariant::Ghost).control_size(ControlSize::Mini)
            .on_press(move |s: &mut State| if !s.expanded.remove(&id) { s.expanded.insert(id); }).build(k)));
    }
    out
}

/// The comment you're writing, in the diff under its lines, as next-step does it.
fn draft_note(s: &State, k: &Kit) -> El {
    let c = &k.c;
    let Some(d) = s.draft.as_ref().filter(|d| d.kind == DraftKind::Comment) else { return el() };
    let place = d.at.as_ref().map_or(String::new(), |(p, a, b)| {
        let f = p.rsplit('/').next().unwrap_or(p);
        if a == b { format!("{f} line {b}") } else { format!("{f} lines {a}–{b}") }
    });
    col().w_full().padding(12.0).pl(14.0)
        .child(
            col().w_full().gap(10.0).padding(14.0).radius(k.radius.lg).fill(c.bg_base).border(1.0, c.border_strong)
                .child(row().w_full().gap(8.0).center_y()
                    .child(text("Comment").font(k.ty.small_medium).color(c.text_strong))
                    .child(small(format!("· {place}"), k, c.text_muted))
                    .child(el().grow(1.0))
                    .child(small("Esc to close", k, c.text_faint)))
                .child(TextArea::new(&d.edit).width(None).rows(4).on_edit(|s: &mut State| &mut s.draft.as_mut().unwrap().edit).build(k))
                .child(row().w_full().gap(8.0)
                    .child(el().grow(1.0))
                    .child(Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(|s: &mut State| s.discard_draft()).build(k))
                    .child(Button::new("Comment").variant(ButtonVariant::Contrast).control_size(ControlSize::Small).shortcut("⌘↵").on_press(|s: &mut State| s.send_draft()).build(k))),
        )
}

/// A review thread's header and body: its opener, its replies with Edit on the ones you wrote,
/// and Reply and Resolve under them. A resolved thread folds to one line until opened.
fn thread(s: &State, top: &Comment, comments: &[Comment], k: &Kit) -> (El, El) {
    let c = &k.c;
    let id = top.id;
    let replies: Vec<&Comment> = comments.iter().filter(|x| x.reply_to == id).collect();
    let draft = s.draft.as_ref().filter(|d| d.target == id && matches!(d.kind, DraftKind::Reply | DraftKind::Resolve(_)));
    let folded = top.resolved && draft.is_none() && !s.open_resolved.contains(&id);
    let mut head = row().gap(8.0).center_y();
    if top.resolved {
        head = head.child(Badge::new("Resolved").variant(BadgeVariant::Success).build(k));
    }
    head = head
        .child(text(top.author.clone()).font(k.ty.small_medium).color(if folded { c.text_muted } else { c.text_base }))
        .child(small(if replies.is_empty() { "comment".to_string() } else { format!("{} {}", replies.len(), if replies.len() == 1 { "reply" } else { "replies" }) }, k, c.text_faint))
        .child(el().grow(1.0));
    if folded {
        let body = row().w_full().gap(8.0).center_y()
            .child(small(gist(&top.body), k, c.text_faint).truncate().shrink().grow(1.0))
            .child(Button::new("Show").variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).on_press(move |s: &mut State| {
                s.open_resolved.insert(id);
                s.refresh_notes();
            }).build(k));
        return (head, body);
    }
    let head = head.child(edit_button(s, top, Place::Line, k));
    // With bots hidden, a bot's opener in a thread a person answered shrinks to its first line.
    let opener = if is_bot(&top.author) && !s.show_bots {
        text(gist(&top.body)).font(k.ty.text_small).color(c.text_muted).wrap()
    } else {
        comment_md(s, top.id, &top.body, k)
    };
    let mut body = col().w_full().gap(10.0).child(opener);
    if let Some(d) = editing(s, top.id) {
        body = col().w_full().gap(10.0).child(editor(&d.edit, 4, "Save", k));
    }
    for r in &replies {
        let text = match editing(s, r.id) {
            Some(d) => editor(&d.edit, 4, "Save", k),
            None => comment_md(s, r.id, &r.body, k),
        };
        body = body.child(col().w_full().gap(4.0).pl(10.0).border_sides([0.0, 0.0, 0.0, 1.0], c.border_weak)
            .child(row().w_full().gap(8.0).center_y().child(small(r.author.clone(), k, c.text_muted)).child(el().grow(1.0)).child(edit_button(s, r, Place::Line, k)))
            .child(text));
    }
    let foot = match draft.map(|d| (d.kind, d)) {
        Some((DraftKind::Reply, d)) => editor(&d.edit, 3, "Reply", k),
        Some((DraftKind::Resolve(r), _)) => row().w_full().gap(8.0).center_y()
            .child(small(if r { "Resolve this thread on GitHub?" } else { "Reopen this thread on GitHub?" }, k, c.text_muted).grow(1.0))
            .child(Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).shortcut("Esc").on_press(|s: &mut State| s.discard_draft()).build(k))
            .child(Button::new(if r { "Resolve" } else { "Reopen" }).variant(ButtonVariant::Contrast).control_size(ControlSize::Small).shortcut("⌘↵").on_press(|s: &mut State| s.send_draft()).build(k)),
        _ => {
            let mut f = row().w_full().gap(4.0).center_y()
                .child(Button::new("Reply").variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).on_press(move |s: &mut State| s.start_reply(id)).build(k));
            // Resolving needs the thread's GitHub ID; without it the button would only fail.
            if !top.thread.is_empty() {
                let now = top.resolved;
                f = f.child(Button::new(if now { "Reopen" } else { "Resolve" }).variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).on_press(move |s: &mut State| s.start_resolve(id, !now)).build(k));
            }
            if top.resolved {
                f = f.child(el().grow(1.0)).child(Button::new("Fold").variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).on_press(move |s: &mut State| {
                    s.open_resolved.remove(&id);
                    s.refresh_notes();
                }).build(k));
            }
            f
        }
    };
    (head, body.child(foot))
}

/// Whether a line thread shows with bots hidden: a person wrote in it.
fn human_thread(top: &Comment, comments: &[Comment]) -> bool {
    !is_bot(&top.author) || comments.iter().any(|r| r.reply_to == top.id && !is_bot(&r.author))
}

fn note(s: &State, a: &Annotation, k: &Kit) -> El {
    let c = &k.c;
    if a.id == "draft" {
        return draft_note(s, k);
    }
    let shell = |accent: Color, head: El, body: El| {
        row().w_full().padding(10.0).pl(14.0).gap(10.0).fill(c.layer_01).border_sides([1.0, 0.0, 1.0, 0.0], c.border_weak)
            .child(el().w(3.0).h(34.0).radius(2.0).fill(accent))
            .child(col().grow(1.0).shrink().min_w(0.0).gap(6.0).child(head).child(body))
    };
    if let Some(id) = a.id.strip_prefix("c-").and_then(|n| n.parse::<u64>().ok()) {
        let comments = s.detail.as_ref().map(|d| d.comments.as_slice()).unwrap_or_default();
        let Some(top) = comments.iter().find(|x| x.id == id) else { return el() };
        let (head, body) = thread(s, top, comments, k);
        return shell(c.info.icon, head, body);
    }
    if let Some(id) = a.id.strip_prefix("o-").and_then(|n| n.parse::<u64>().ok()) {
        let comments = s.detail.as_ref().map(|d| d.comments.as_slice()).unwrap_or_default();
        let Some(top) = comments.iter().find(|x| x.id == id) else { return el() };
        let (head, body) = thread(s, top, comments, k);
        let head = row().w_full().gap(8.0).center_y()
            .child(Badge::new("Outdated").variant(BadgeVariant::Subtle).build(k))
            .child(small("on this file; a later push changed its lines", k, c.text_faint))
            .child(el().w(4.0))
            .child(head.grow(1.0));
        return shell(c.text_faint, head, body);
    }
    let n: usize = a.id.trim_start_matches("look-").parse().unwrap_or(0);
    let body = s.briefs.get(&s.diff_for).and_then(|b| b.looks.get(n)).map_or(String::new(), |l| l.note.clone());
    shell(pod_color(), text(format!("AI brief · look {}", n + 1)).font(k.ty.small_medium).color(pod_color()), text(body).font(k.ty.ui).color(c.text_base).wrap())
}

fn files_panel(s: &State, k: &Kit) -> El {
    let c = &k.c;
    let mode = SegmentedControl::new(&["Tree", "List"], Some(!s.tree_view as usize))
        .fit()
        .on_pick(|s: &mut State, n, _: &mut Tx| s.tree_view = n == 0)
        .build(k);
    let head = row().w_full().gap(8.0).center_y().px(8.0)
        .child(small(format!("FILES · {}", s.diff.files().len()), k, c.text_faint).grow(1.0))
        .child(mode);
    let body = if s.tree_view {
        let (looks, faint) = (pod_color(), c.text_faint);
        Tree::new(|s: &State| &s.files, |s: &mut State| &mut s.files, FileNode::label)
            .name("Changed files")
            .row(move |n, r| {
                let item = TreeItem::file(n, r);
                match n.data {
                    Some(f) if f.looks > 0 => item.changes(f.added, f.removed).dot(looks),
                    Some(f) => item.changes(f.added, f.removed),
                    None => item.label_color(faint),
                }
            })
            .on_select(|s: &mut State, id, tx: &mut Tx| {
                if let Some(i) = s.files.get(id).and_then(|n| n.data) {
                    s.go_to_file(i.idx, tx);
                }
            })
            .scroll_bar(true)
            .build(s, k)
            .grow(1.0)
            .min_h(0.0)
    } else {
        let mut list = col().gap(1.0);
        for (n, f) in s.diff.files().iter().enumerate() {
            let path = f.path().to_string();
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            let dir = path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
            let looks = s.diff.annotations().iter().any(|a| a.file == n && a.id.starts_with("look-"));
            list = list.child(
                row().w_full().px(8.0).py(5.0).gap(8.0).center_y().radius(k.radius.md).hover_fill(c.hover)
                    .on_press(move |s: &mut State, tx: &mut Tx| s.go_to_file(n, tx))
                    .child(col().grow(1.0).shrink().min_w(0.0).gap(1.0).child(text(name).font(k.ty.ui).color(c.text_base).truncate()).child(small(dir, k, c.text_faint).truncate_head()))
                    .child(if looks { dot(pod_color()) } else { el() })
                    .child(small(format!("+{} −{}", f.additions(), f.deletions()), k, c.text_faint)),
            );
        }
        col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list)
    };
    col().w(270.0).h_full().padding(12.0).gap(10.0).fill(c.bg_deep).border_sides([0.0, 1.0, 0.0, 0.0], c.border_weak).child(head).child(body)
}

fn toggle(label: &str, key: &str, on: bool, k: &Kit, f: impl Fn(&mut State) + 'static) -> El {
    Button::new(label)
        .variant(if on { ButtonVariant::Neutral } else { ButtonVariant::Ghost })
        .control_size(ControlSize::Small)
        .shortcut(key)
        .on_press(f)
        .build(k)
}

fn top_bar(s: &State, i: &Item, k: &Kit, inset: f32) -> El {
    let c = &k.c;
    let split = s.diff.mode() == DiffMode::Split;
    let mode = SegmentedControl::new(&["Unified", "Split"], Some(split as usize))
        .width(Some(150.0))
        .on_pick(|s: &mut State, n, _: &mut Tx| {
            s.diff.set_mode(if n == 1 { DiffMode::Split } else { DiffMode::Unified });
            baton_core::db::set_setting("diff_mode", if n == 1 { "split" } else { "unified" });
        })
        .build(k);
    let n_comments = s.diff.annotations().iter().filter(|a| a.id.starts_with("c-") || a.id.starts_with("o-")).count();
    // The description opens with the title, so the bar shows it only once that has scrolled
    // away, as Graphite does; clicking it brings the description back.
    let title = if s.show_desc && s.intro_scroll < TITLE_H {
        el().grow(1.0)
    } else {
        row().gap(10.0).center_y().grow(1.0).shrink().min_w(0.0).px(6.0).py(4.0).radius(k.radius.md).hover_fill(c.hover)
            .help("Back to the description (I)")
            .on_press(|s: &mut State| s.show_intro())
            .child(text(format!("#{}", i.pr.number)).font(k.ty.mono).color(c.text_muted))
            .child(text(i.pr.title.clone()).font(k.ty.ui_medium).color(c.text_strong).truncate().shrink())
    };
    row()
        .w_full()
        .h(56.0)
        .px(16.0)
        .pl((inset + 12.0).max(16.0))
        .gap(10.0)
        .center_y()
        .window_drag()
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_weak)
        .child(row().gap(2.0).center_y()
            .child(IconButton::new(&rune_kit::glyphs::CHEVRON_LEFT).variant(IconButtonVariant::Ghost).control_size(ControlSize::Small).label("Back").help("Back (Esc)").on_press(|s: &mut State| s.go_back()).build(k))
            .child(IconButton::new(&crate::everything::HOME).variant(IconButtonVariant::Ghost).control_size(ControlSize::Small).label("Home").help("Everything (⌘1)").on_press(|s: &mut State| s.go(crate::Screen::Home, crate::View::Everything)).build(k)))
        .child(title)
        .child(toggle("Description", "I", s.show_desc, k, |s: &mut State| if s.show_desc { s.show_desc = false } else { s.show_intro() }))
        .child(toggle(&format!("Comments {n_comments}"), "⇧C", s.show_comments, k, |s: &mut State| s.toggle_comments(false)))
        .child(toggle("Bots", "⇧B", s.show_bots, k, |s: &mut State| s.toggle_comments(true)))
        .child(mode)
}

/// Image and link sources in a PR body, so their pictures can be fetched before they show.
pub fn image_urls(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (open, close) in [("](", ")"), ("src=\"", "\"")] {
        let mut rest = body;
        while let Some(a) = rest.find(open) {
            rest = &rest[a + open.len()..];
            let Some(b) = rest.find(close) else { break };
            let u = rest[..b].split_whitespace().next().unwrap_or_default();
            let picture = u.contains("user-attachments/assets") || [".png", ".jpg", ".jpeg", ".gif", ".webp"].iter().any(|e| u.to_lowercase().ends_with(e));
            if u.starts_with("https://") && picture && !out.iter().any(|x| x == u) {
                out.push(u.to_string());
            }
        }
    }
    out
}

/// The description and the conversation, in a band above the diff. The wheel scrolls the band
/// away before the diff moves, so they read as one page; `hidden` is how much has scrolled off.
/// How far the description scrolls before its title is gone and the bar shows it instead.
const TITLE_H: f32 = 72.0;

fn intro(s: &State, i: &Item, hidden: f32, k: &Kit) -> El {
    let c = &k.c;
    let num = i.pr.number;
    let draft = |kind: DraftKind| s.draft.as_ref().filter(|d| d.pr == num && d.kind == kind);
    let (desc, desc_head) = match draft(DraftKind::Body) {
        Some(d) => (editor(&d.edit, 16, "Save", k), el()),
        None => {
            let body = if i.pr.body.trim().is_empty() { "_No description._" } else { i.pr.body.as_str() };
            (body_view(s, body, k), Button::new("Edit").variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).on_press(move |s: &mut State| s.start_draft(num, DraftKind::Body)).build(k))
        }
    };
    let composer = match draft(DraftKind::Note) {
        Some(d) => editor(&d.edit, 4, "Comment", k),
        None => row().child(Button::new("Add a comment").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).on_press(move |s: &mut State| s.start_draft(num, DraftKind::Note)).build(k)),
    };
    let hint = row().gap(6.0).center_y()
        .child(crate::home::key_hint("J", k))
        .child(small("or scroll to read the diff, K on the first hunk comes back", k, c.text_faint));
    // The height comes from layout itself, not a read in the view, which can lag a frame and
    // leave the wheel handler thinking there is nothing to scroll away.
    let content = row().key("pr-intro").w_full().mt(-hidden).justify_center()
        .on_layout(|s: &mut State, r: [f32; 4]| s.intro_h.set(r[3]))
        .child(
        col().w_full().max_w(860.0).padding(28.0).pb(24.0).gap(16.0)
            .child(row().w_full().gap(12.0)
                .child(col().grow(1.0).shrink().min_w(0.0).gap(6.0)
                    .child(text(i.pr.title.clone()).font(rune::TextStyle { size: 22.0, line_height: 30.0, weight: 600.0, ..k.ty.body_medium }).color(c.text_strong).wrap())
                    .child(small(format!("#{num} · {} · {} → {}", i.pr.author, i.pr.head, i.pr.base), k, c.text_faint).truncate())
                    .child(size_line(i, k)))
                .child(desc_head))
            .child(desc)
            .child(el().w_full().h(1.0).fill(c.border_weak))
            .child(text("Conversation").font(k.ty.small_medium).color(c.text_faint))
            .child(conversation(s, k))
            .child(composer)
            .child(hint),
    );
    let mut band = col().w_full().min_h(0.0).shrink().fill(c.bg_base).border_sides([0.0, 0.0, 1.0, 0.0], c.border_strong).clip_y().child(content);
    if hidden > 0.0 {
        band = band.h((s.intro_h.get() - hidden).max(0.0));
    }
    band
}

/// The retuned diff: 12 pt code on 18 pt rows, faint add and remove tints with the bar and word
/// highlights doing the work, and quiet "N unmodified lines" rows instead of raw @@ headers.
fn retune(d: DiffView<State>, k: &Kit) -> DiffView<State> {
    let c = &k.c;
    let bg = c.bg_base;
    let (add, del) = (c.success.icon, c.danger.icon);
    let look = DiffLook::from_kit(k)
        // Mixed in linear light, so a little goes a long way on a dark background.
        .added(bg.mix(add, 0.01), bg.mix(add, 0.02), bg.mix(add, 0.06))
        .removed(bg.mix(del, 0.01), bg.mix(del, 0.02), bg.mix(del, 0.06))
        .gap(bg)
        .header(c.bg_base);
    d.look(look)
        .code_font(rune::TextStyle { size: k.text_size(12.0), line_height: k.text_size(18.0), ..k.ty.mono })
        .fold_row(FoldRow::LineInfo)
        .scroll_bar(true)
}

/// Floats over the bottom of the diff: review and comment where you read, not in the side panel.
fn review_bar(s: &State, i: &Item, k: &Kit) -> El {
    use crate::states::{Bar, Merge};
    use baton_core::act::Verdict;
    let c = &k.c;
    let num = i.pr.number;
    let card = col().w(560.0).gap(10.0).padding(12.0).radius(k.radius.lg).fill(c.bg_deep).border(1.0, c.border_strong);
    let line = |lead: El, label: String| row().gap(8.0).padding(8.0).px(14.0).center_y().radius(k.radius.lg).fill(c.bg_deep).border(1.0, c.border_strong)
        .child(lead).child(text(label).font(k.ty.ui_medium).color(c.text_strong));
    let (verdicts, standing, merge, close) = match crate::states::bar(i, &s.snap.viewer, s.draft.as_ref(), s.sends.doing(num)) {
        // A merged or closed PR has nothing left to review or merge.
        Bar::Ended(end) => {
            let label = if end == "Merged" { format!("Merged into {}", i.pr.base) } else { "Closed without merging".to_string() };
            return line(dot(c.text_muted), label);
        }
        // One send at a time: no button starts another until this one lands.
        Bar::Sending(doing) => return line(Spinner::new().size(12.0).build(k), doing),
        Bar::Review { choices, pick } => {
            let Some(d) = s.draft.as_ref() else { return el() };
            let label = |kind: &DraftKind| match kind { DraftKind::Approve => "Approve", DraftKind::RequestChanges => "Request changes", _ => "Comment" };
            let labels: Vec<&str> = choices.iter().map(label).collect();
            let seg = SegmentedControl::new(&labels, Some(pick))
                .fit()
                .on_pick(move |s: &mut State, n, _: &mut Tx| s.set_verdict(choices.get(n).copied().unwrap_or(DraftKind::Review)))
                .build(k);
            return card
                .child(row().w_full().gap(8.0).center_y().child(seg).child(el().grow(1.0)).child(small("Esc to close", k, c.text_faint)))
                .child(TextArea::new(&d.edit).width(None).rows(3).on_edit(|s: &mut State| &mut s.draft.as_mut().unwrap().edit).build(k))
                .child(row().w_full().gap(8.0).child(el().grow(1.0))
                    .child(Button::new("Submit review").variant(ButtonVariant::Contrast).control_size(ControlSize::Small).shortcut("⌘↵").on_press(|s: &mut State| s.send_draft()).build(k)));
        }
        // Merging and closing draft here too, over the diff, and go out only on ⌘↵.
        Bar::Drafting => return col().w(560.0).child(crate::home::draft_box(s, k)),
        // A draft written in the diff or the description has its own buttons; the bar would cover them.
        Bar::Inline => return el(),
        Bar::Buttons { verdicts, standing, merge, close } => (verdicts, standing, merge, close),
    };
    let comment = match s.line_sel {
        Some(_) => Button::new("Comment on lines").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).shortcut("C").on_press(|s: &mut State| if let Some(r) = s.line_sel { s.start_comment(r) }).build(k),
        None => small("Click line numbers to pick lines", k, c.text_faint),
    };
    let mut bar = row().gap(8.0).padding(6.0).pl(12.0).center_y().radius(k.radius.lg).fill(c.bg_deep).border(1.0, c.border_strong).child(comment).child(el().w(4.0));
    bar = bar.child(Button::new("Review").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).shortcut("R").on_press(|s: &mut State| s.set_verdict(DraftKind::Review)).build(k));
    // Your standing verdict shows in place of its button; the other one still changes it.
    let done = |label: &str, color: Color| {
        row().h(26.0).px(10.0).gap(6.0).center_y().radius(k.radius.md).fill(color.alpha(0.14)).border(1.0, color.alpha(0.4))
            .child(dot(color)).child(text(label.to_string()).font(k.ty.small_medium).color(color))
    };
    if verdicts {
        bar = bar.child(match standing {
            Some(Verdict::RequestChanges) => done("Changes requested", c.danger.icon),
            _ => Button::new("Request changes").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).shortcut("N").on_press(|s: &mut State| s.set_verdict(DraftKind::RequestChanges)).build(k),
        });
        bar = bar.child(match standing {
            Some(Verdict::Approve) => done("Approved", c.success.icon),
            _ => Button::new("Approve").variant(ButtonVariant::Contrast).control_size(ControlSize::Small).shortcut("A").on_press(|s: &mut State| s.set_verdict(DraftKind::Approve)).build(k),
        });
    }
    // Green and approved merges now; anything else asks GitHub to merge once it is.
    let merge = match merge {
        Merge::Now => Some(Button::new("Merge").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).shortcut("M").on_press(move |s: &mut State| s.start_draft(num, DraftKind::Squash)).build(k)),
        Merge::WhenGreen => Some(Button::new("Merge when CI passes").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).shortcut("M").on_press(move |s: &mut State| s.start_draft(num, DraftKind::AutoSquash)).build(k)),
        Merge::Queued => Some(done("Merges when CI passes", c.success.icon)),
        Merge::No => None,
    };
    if let Some(m) = merge {
        bar = bar.child(el().w(1.0).h(18.0).fill(c.border_weak)).child(m);
    }
    if close {
        bar = bar.child(Button::new("Close").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |s: &mut State| s.start_draft(num, DraftKind::Close)).build(k));
    }
    bar
}

fn section(title: &str, extra: Option<String>, body: El, k: &Kit) -> El {
    let c = &k.c;
    col().w_full().gap(8.0)
        .child(row().gap(6.0).center_y().child(text(title.to_uppercase()).font(k.ty.small_medium).color(c.text_faint)).child(small(extra.unwrap_or_default(), k, c.text_faint)))
        .child(body)
}

/// A rounded pill: a leading mark and a label.
fn pill(lead: El, label: String, k: &Kit) -> El {
    let c = &k.c;
    row().h(24.0).pl(4.0).pr(10.0).gap(6.0).center_y().radius(12.0).fill(c.layer_02).border(1.0, c.border_weak)
        .child(lead)
        .child(text(label).font(k.ty.small_medium).color(c.text_base))
}

fn avatar(login: &str, ring: Color, k: &Kit) -> El {
    let initial = login.chars().next().unwrap_or('?').to_ascii_uppercase().to_string();
    row().size(18.0, 18.0).radius(9.0).center().fill(k.c.layer_03).border(1.5, ring).child(text(initial).font(k.ty.small_medium).color(k.c.text_strong))
}

fn checks_view(s: &State, i: &Item, k: &Kit) -> El {
    let c = &k.c;
    let Some(d) = s.detail.as_ref().filter(|d| d.pr == i.pr.number) else {
        return small("Loading checks…", k, c.text_faint);
    };
    let fail: Vec<_> = d.checks.iter().filter(|x| x.state == "fail").collect();
    let pending = d.checks.iter().filter(|x| x.state == "pending").count();
    let passed = d.checks.len() - fail.len() - pending;
    let mut out = col().w_full().gap(6.0).child(
        row().gap(10.0)
            .child(row().gap(5.0).center_y().child(dot(c.danger.icon)).child(small(format!("{} failing", fail.len()), k, c.text_muted)))
            .child(row().gap(5.0).center_y().child(dot(c.text_faint)).child(small(format!("{pending} running"), k, c.text_muted)))
            .child(row().gap(5.0).center_y().child(dot(c.success.icon)).child(small(format!("{passed} passed"), k, c.text_muted))),
    );
    for x in fail.iter().take(8) {
        let url = x.url.clone();
        let name = x.name.rsplit(" / ").next().unwrap_or(&x.name).to_string();
        out = out.child(
            row().w_full().px(8.0).py(6.0).gap(8.0).center_y().radius(k.radius.md).fill(c.danger.bg).hover_fill(c.hover)
                .on_press(move |_: &mut State| baton_core::act::open(&url))
                .child(dot(c.danger.icon))
                .child(col().grow(1.0).shrink().min_w(0.0).gap(1.0)
                    .child(text(name).font(k.ty.small_medium).color(c.text_base).truncate())
                    .child(if x.summary.is_empty() { el() } else { small(x.summary.clone(), k, c.text_muted).truncate() }))
                .child(small("Logs ↗", k, c.text_faint)),
        );
    }
    if fail.len() > 8 {
        out = out.child(small(format!("and {} more", fail.len() - 8), k, c.text_faint));
    }
    out
}

fn reviewers_view(i: &Item, k: &Kit) -> El {
    let c = &k.c;
    let mut pills = row().w_full().gap(6.0).flex_wrap();
    let mut any = false;
    for (who, state) in i.pr.reviews.iter().filter(|(w, _)| !is_bot(w) && *w != i.pr.author) {
        let (ring, label) = match state.as_str() {
            "APPROVED" => (c.success.icon, format!("{who} ✓")),
            "CHANGES_REQUESTED" => (c.danger.icon, format!("{who} ✕")),
            _ => (c.info.icon, who.clone()),
        };
        pills = pills.child(pill(avatar(who, ring, k), label, k));
        any = true;
    }
    for who in i.pr.requested.iter().filter(|w| !i.pr.reviews.iter().any(|(r, _)| r == *w)) {
        pills = pills.child(pill(avatar(who, c.border_strong, k), format!("{who} · waiting"), k));
        any = true;
    }
    if any { pills } else { small("No one yet", k, c.text_faint) }
}

fn labels_view(i: &Item, k: &Kit) -> El {
    let mut pills = row().w_full().gap(6.0).flex_wrap();
    for l in &i.pr.labels {
        let color = rune::color::hex(&format!("#{}", l.color)).unwrap_or(k.c.text_muted);
        pills = pills.child(pill(row().size(16.0, 16.0).center().child(dot(color)), l.name.clone(), k));
    }
    pills
}

/// The PR's stack, bottom first, this PR marked; each row opens its PR.
fn stack_view(s: &State, i: &Item, k: &Kit) -> El {
    let c = &k.c;
    let Some(st) = &i.stack else { return el() };
    let mut prs: Vec<&Item> = s.snap.items.iter().filter(|x| x.stack.as_ref().is_some_and(|y| y.bottom == st.bottom)).collect();
    prs.sort_by_key(|x| x.stack.as_ref().map_or(0, |y| y.pos));
    let mut out = col().w_full().gap(1.0);
    for p in prs.iter().rev() {
        let num = p.pr.number;
        let here = num == i.pr.number;
        let pos = p.stack.as_ref().map_or(0, |y| y.pos);
        out = out.child(
            row().w_full().h(28.0).px(8.0).gap(8.0).center_y().radius(k.radius.md)
                .fill(if here { c.layer_02 } else { Color::TRANSPARENT })
                .hover_fill(c.hover)
                .on_press(move |s: &mut State| s.open_pr(num))
                .child(col().w(10.0).h_full().center().child(el().w(2.0).grow(1.0).fill(if pos == 1 { Color::TRANSPARENT } else { c.border_strong })))
                .child(dot(ball_color(p.ball, k)))
                .child(text(format!("#{num}")).font(k.ty.mono).color(if here { c.text_strong } else { c.text_muted }))
                .child(text(p.pr.title.clone()).font(k.ty.small).color(if here { c.text_strong } else { c.text_muted }).truncate().shrink().grow(1.0)),
        );
    }
    out.child(small(format!("→ {}", prs.first().map_or(i.pr.base.as_str(), |b| b.pr.base.as_str())), k, c.text_faint).px(8.0))
}

/// The brief's places to look, numbered: 1–3 or a click scrolls the diff there.
fn checks_list(b: &Brief, k: &Kit) -> El {
    let c = &k.c;
    let mut list = col().w_full().gap(4.0);
    for (n, l) in b.looks.iter().enumerate() {
        let (path, line) = (l.path.clone(), l.line);
        let file = l.path.rsplit('/').next().unwrap_or(&l.path).to_string();
        list = list.child(
            row().w_full().gap(10.0).padding(8.0).radius(k.radius.md).hover_fill(c.hover)
                .on_press(move |s: &mut State, tx: &mut Tx| s.jump_to(&path, line, tx))
                .child(crate::home::key_hint(format!("{}", n + 1), k))
                .child(col().grow(1.0).shrink().min_w(0.0).gap(3.0)
                    .child(text(format!("{file}:{line}")).font(k.ty.mono).color(c.text_muted).truncate())
                    .child(text(l.note.clone()).font(k.ty.text_small).color(c.text_base).wrap())),
        );
    }
    list
}

/// ⌘L: a private chat about the PR, in place of the side panel.
fn ask_panel(s: &State, k: &Kit) -> El {
    let c = &k.c;
    let Some(chat) = &s.ask else { return el() };
    let pick = match chat.scope {
        Scope::Lines { .. } => 0,
        Scope::File { .. } => 1,
        Scope::Pr => 2,
    };
    let scopes = SegmentedControl::new(&["Lines", "File", "PR"], Some(pick))
        .width(Some(180.0))
        .on_pick(|s: &mut State, n, _: &mut Tx| s.set_ask_scope(n))
        .build(k);
    let head = col().w_full().gap(10.0).padding(16.0).border_sides([0.0, 0.0, 1.0, 0.0], c.border_weak)
        .child(row().w_full().gap(8.0).center_y()
            .child(text("Ask").font(k.ty.body_medium).color(c.text_strong))
            .child(small("private, never posted", k, c.text_faint))
            .child(el().grow(1.0))
            .child(Button::new("Close").variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).shortcut("Esc").on_press(|s: &mut State| s.ask = None).build(k)))
        .child(row().w_full().gap(10.0).center_y().child(scopes).child(small(chat.scope.label(), k, c.text_muted).truncate().shrink()));
    let mut turns = col().w_full().gap(18.0).padding(16.0);
    if chat.turns.is_empty() {
        turns = turns.child(
            col().gap(8.0)
                .child(text("Ask what this code does, why it changed, what calls it, or what could break.").font(k.ty.text_small).color(c.text_muted).wrap())
                .child(small("Pick lines in the gutter first to ask about them. Answers cite lines you can click to jump to.", k, c.text_faint).wrap()),
        );
    }
    for t in &chat.turns {
        let q = col().w_full().gap(4.0).padding(10.0).radius(k.radius.md).fill(c.layer_02)
            .child(small(t.scope.label(), k, c.text_faint))
            .child(text(t.q.clone()).font(k.ty.ui).color(c.text_strong).wrap());
        let a = match &t.a {
            None => row().gap(8.0).center_y().child(Spinner::new().size(12.0).build(k)).child(small("Reading the code…", k, c.text_muted)),
            Some(Err(e)) => text(e.clone()).font(k.ty.text_small).color(c.danger.fg).wrap(),
            Some(Ok(answer)) => Markdown::new(baton_core::ask::link_citations(answer))
                .on_link_tx(|s: &mut State, url: &str, tx: &mut Tx| match url.strip_prefix("baton:").and_then(baton_core::ask::citation) {
                    Some((path, line)) => s.jump_to(&path, line, tx),
                    None => baton_core::act::open(url),
                })
                .build(k),
        };
        turns = turns.child(col().w_full().gap(10.0).child(q).child(a));
    }
    let input = TextInput::new(&chat.edit)
        .placeholder(format!("Ask about {}…", chat.scope.label()))
        .width(None)
        .on_edit_opt(|s: &mut State| s.ask.as_mut().map(|c| &mut c.edit))
        .on_submit(|s: &mut State, _: &mut Tx| s.send_ask())
        .build(k);
    col()
        .w(420.0)
        .h_full()
        .fill(c.bg_deep)
        .border_sides([0.0, 0.0, 0.0, 1.0], c.border_weak)
        .child(head)
        .child(col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::stick_bottom()).child(turns))
        .child(col().w_full().padding(12.0).gap(6.0).border_sides([1.0, 0.0, 0.0, 0.0], c.border_weak)
            .child(input)
            .child(small("↵ asks · ⌘L picks the lines or file again · Esc closes", k, c.text_faint)))
}

/// How big the PR is, as GitHub shows it: lines added and removed, a five-block bar of the
/// split, and the total lines and files.
fn size_line(i: &Item, k: &Kit) -> El {
    let c = &k.c;
    let (a, d) = (i.pr.additions, i.pr.deletions);
    let total = a + d;
    let green = if total == 0 { 0 } else { ((a as f32 / total as f32) * 5.0).round() as u32 };
    let mut bar = row().gap(2.0).center_y();
    for n in 0..5 {
        let fill = if total == 0 { c.border_base } else if n < green { c.success.icon } else { c.danger.icon };
        bar = bar.child(el().size(8.0, 8.0).radius(2.0).fill(fill));
    }
    let files = if i.pr.files == 1 { "1 file".to_string() } else { format!("{} files", i.pr.files) };
    row().gap(10.0).center_y()
        .child(text(format!("+{a}")).font(k.ty.mono).color(c.success.icon))
        .child(text(format!("−{d}")).font(k.ty.mono).color(c.danger.icon))
        .child(bar)
        .child(small(format!("{total} lines changed in {files}"), k, c.text_muted))
}

/// Whether the diff can place this line comment; one it can't shows in the conversation.
pub fn placed(s: &State, x: &Comment) -> bool {
    x.line > 0 && s.diff.files().iter().any(|f| f.path() == x.path || f.path().ends_with(&x.path) || x.path.ends_with(f.path()))
}

/// Every comment on the PR, line threads and conversation, oldest first. Clicking one goes
/// to it: a line thread in the diff, anything else in the conversation.
fn comments_tab(s: &State, k: &Kit) -> El {
    let c = &k.c;
    let Some(d) = s.detail.as_ref().filter(|d| d.pr == s.diff_for) else {
        return col().padding(18.0).child(small("Loading comments…", k, c.text_faint));
    };
    let mut rows: Vec<(String, El)> = Vec::new();
    let entry = |x: &Comment, place: String, outdated: bool, replies: usize, resolved: bool| {
        let id = x.id;
        let verb = match x.state.as_str() {
            "APPROVED" => Some(("approved", c.success.icon)),
            "CHANGES_REQUESTED" => Some(("requested changes", c.danger.icon)),
            _ => None,
        };
        let mut head = row().w_full().gap(8.0).center_y()
            .child(person(&x.author, k))
            .child(text(x.author.trim_end_matches("[bot]").to_string()).font(k.ty.small_medium).color(c.text_strong).truncate().shrink())
            .child(el().grow(1.0))
            .child(small(when(&x.created_at), k, c.text_faint));
        if let Some((v, color)) = verb {
            head = head.child(small(v, k, color));
        }
        let mut meta = row().w_full().gap(6.0).center_y();
        if resolved {
            meta = meta.child(Badge::new("Resolved").variant(BadgeVariant::Success).build(k));
        }
        if outdated {
            meta = meta.child(Badge::new("Outdated").variant(BadgeVariant::Subtle).build(k));
        }
        meta = meta.child(text(place).font(k.ty.mono).color(c.text_muted).truncate().shrink());
        if replies > 0 {
            meta = meta.child(el().grow(1.0)).child(small(format!("{replies} {}", if replies == 1 { "reply" } else { "replies" }), k, c.text_faint));
        }
        let body = gist(&x.body);
        col().w_full().gap(6.0).padding(10.0).radius(k.radius.md).hover_fill(c.hover).border(1.0, c.border_weak)
            .on_press(move |s: &mut State, tx: &mut Tx| s.jump_to_comment(id, tx))
            .child(head)
            .child(meta)
            .child(if body.is_empty() { el() } else { text(body).font(k.ty.text_small).color(c.text_base).wrap() })
    };
    for top in d.comments.iter().filter(|x| x.reply_to == 0 && (s.show_bots || human_thread(x, &d.comments))) {
        let file = top.path.rsplit('/').next().unwrap_or(&top.path);
        let ok = placed(s, top);
        let line = if ok { top.line } else { top.original_line };
        let replies = d.comments.iter().filter(|r| r.reply_to == top.id).count();
        rows.push((top.created_at.clone(), entry(top, format!("{file}:{line}"), !ok, replies, top.resolved)));
    }
    for x in d.conversation.iter().filter(|x| s.show_bots || !is_bot(&x.author)) {
        if x.body.trim().is_empty() && x.state.is_empty() {
            continue;
        }
        rows.push((x.created_at.clone(), entry(x, "Conversation".into(), false, 0, false)));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    if rows.is_empty() {
        return col().w_full().gap(8.0).padding(12.0).child(bots_row(s, k)).child(small("No comments yet.", k, c.text_faint).px(4.0));
    }
    let mut list = col().w_full().gap(8.0).padding(12.0).child(bots_row(s, k));
    for (_, r) in rows {
        list = list.child(r);
    }
    list
}

/// Bot comments are hidden or shown, always in sight, with the button that flips it (⇧B).
fn bots_row(s: &State, k: &Kit) -> El {
    let c = &k.c;
    let hidden = s.detail.as_ref().filter(|d| d.pr == s.diff_for).map_or(0, |d| {
        d.comments.iter().filter(|x| x.reply_to == 0 && !human_thread(x, &d.comments)).count() + d.conversation.iter().filter(|x| is_bot(&x.author)).count()
    });
    let (line, button) = if s.show_bots {
        ("Showing bot comments".to_string(), "Hide bots")
    } else if hidden == 0 {
        ("No bot comments".to_string(), "Show bots")
    } else {
        (format!("Hiding {hidden} bot {}", if hidden == 1 { "comment" } else { "comments" }), "Show bots")
    };
    row().w_full().gap(8.0).px(10.0).py(6.0).center_y().radius(k.radius.md).fill(c.layer_01)
        .child(text("⚙").font(k.ty.small).color(c.text_faint))
        .child(small(line, k, c.text_muted).grow(1.0).truncate().shrink())
        .child(crate::home::key_hint("⇧B", k))
        .child(Button::new(button).variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).on_press(|s: &mut State| s.toggle_comments(true)).build(k))
}

/// How many comments the Comments tab lists.
fn comment_count(s: &State) -> usize {
    s.detail.as_ref().filter(|d| d.pr == s.diff_for).map_or(0, |d| {
        d.comments.iter().filter(|x| x.reply_to == 0 && (s.show_bots || human_thread(x, &d.comments))).count()
            + d.conversation.iter().filter(|x| (s.show_bots || !is_bot(&x.author)) && !(x.body.trim().is_empty() && x.state.is_empty())).count()
    })
}

fn side(s: &State, i: &Item, k: &Kit) -> El {
    let c = &k.c;
    let num = i.pr.number;
    // width(None) has the control fill the panel itself, so its indicator and segments line up.
    let tabs = row().w_full().padding(12.0).border_sides([0.0, 0.0, 1.0, 0.0], c.border_weak)
        .child(SegmentedControl::new(&["Details", "Comments"], Some(s.side_tab.min(1)))
            .as_tabs()
            .width(None)
            .trailing(1, Badge::new(comment_count(s).to_string()).variant(BadgeVariant::Subtle).build(k))
            .on_pick(|s: &mut State, n, _: &mut Tx| s.side_tab = n)
            .build(k));
    if s.side_tab == 1 {
        return col().w(340.0).h_full().fill(c.bg_deep).border_sides([0.0, 0.0, 0.0, 1.0], c.border_weak)
            .child(tabs)
            .child(col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(comments_tab(s, k)));
    }
    let decision = match (i.pr.draft, i.pr.review_decision.as_str()) {
        _ if i.pr.ended().is_some() => Badge::new(i.pr.ended().unwrap_or_default()).variant(BadgeVariant::Neutral).build(k),
        (true, _) => Badge::new("Draft").variant(BadgeVariant::Subtle).build(k),
        (_, "APPROVED") => Badge::new("Approved").variant(BadgeVariant::Success).build(k),
        (_, "CHANGES_REQUESTED") => Badge::new("Changes requested").variant(BadgeVariant::Danger).build(k),
        _ => Badge::new("Needs review").variant(BadgeVariant::Warning).build(k),
    };
    let conflict = if i.pr.is_open() && i.pr.mergeable == "CONFLICTING" { Badge::new("Conflicts").variant(BadgeVariant::Danger).build(k) } else { el() };
    let status = col().w_full().gap(8.0)
        .child(row().gap(6.0).center_y().child(decision).child(conflict))
        .child(row().gap(8.0).center_y().child(dot(ball_color(i.ball, k))).child(text(i.why.clone()).font(k.ty.ui).color(c.text_base).wrap().shrink()))
        .child(small(format!("{} · {} → {} · +{} −{}", i.pr.author, i.pr.head, i.pr.base, i.pr.additions, i.pr.deletions), k, c.text_faint).wrap());
    let summary = match s.briefs.get(&num) {
        Some(b) => text(b.summary.clone()).font(k.ty.text_small).color(c.text_base).wrap(),
        None if s.briefing.contains(&num) => small("Writing the brief…", k, c.text_muted),
        None => small("No brief for this commit.", k, c.text_faint),
    };
    let looks = s.briefs.get(&num).map(|b| format!("· {} notes in the diff", b.looks.len()));
    let mut body = col().w_full().padding(18.0).gap(22.0)
        .child(status)
        .child(section("Summary", looks, col().w_full().gap(10.0).child(s.briefs.get(&num).map_or_else(el, |b| crate::home::call_view(b, k))).child(summary).child(s.briefs.get(&num).map_or_else(el, |b| checks_list(b, k))), k))
        .child(section("Checks", None, checks_view(s, i, k), k))
        .child(section("Reviewers", None, reviewers_view(i, k), k));
    if !i.pr.labels.is_empty() {
        body = body.child(section("Labels", None, labels_view(i, k), k));
    }
    if let Some(st) = &i.stack {
        body = body.child(section("Stack", Some(format!("· {} of {}", st.pos, st.len)), stack_view(s, i, k), k));
    }
    body = body.child(section("Agent thread", None, crate::home::thread_link(i, k), k));

    let actions = if s.draft.as_ref().is_some_and(|d| d.pr == num && d.kind == DraftKind::Action) {
        crate::home::draft_box(s, k)
    } else {
        let u = i.pr.url.clone();
        let mut a = col().w_full().gap(8.0);
        if let Some(act) = i.action.filter(|_| i.pr.is_open() && i.kind == Kind::Mine && !s.sends.doing(num).is_some()) {
            a = a.child(Button::new(act.label()).variant(ButtonVariant::Contrast).shortcut("D").on_press(move |s: &mut State| s.start_draft(num, DraftKind::Action)).build(k).w_full());
        }
        a.child(crate::home::send_status(s, num, k)).child(
            row().w_full().gap(8.0)
                .child(Button::new("Open on GitHub").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |_: &mut State| baton_core::act::open(&u)).build(k).grow(1.0))
                .child(Button::new("Copy").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).shortcut("⌘C").on_press(move |s: &mut State, tx: &mut Tx| s.copy_pr(num, tx)).build(k).grow(1.0))
                .child(if i.stack.is_some() { Button::new("Copy stack").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).shortcut("⌘⇧C").on_press(move |s: &mut State, tx: &mut Tx| s.copy_stack(num, tx)).build(k).grow(1.0) } else { el() }),
        )
    };
    let _ = Ball::You;
    col()
        .w(340.0)
        .h_full()
        .fill(c.bg_deep)
        .border_sides([0.0, 0.0, 0.0, 1.0], c.border_weak)
        .child(tabs)
        .child(col().w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(body))
        .child(col().w_full().padding(16.0).border_sides([1.0, 0.0, 0.0, 0.0], c.border_weak).child(actions))
}

/// The PR page while GitHub is read for a PR Baton doesn't track: its number and a spinner at
/// once, or why it failed with Try again.
fn opening(s: &State, k: &Kit, inset: f32) -> El {
    let c = &k.c;
    let n = s.diff_for;
    let err = s.opening.as_ref().filter(|o| o.0 == n).and_then(|o| o.1.clone());
    let bar = row().w_full().h(56.0).px(16.0).pl((inset + 12.0).max(16.0)).gap(10.0).center_y().window_drag()
        .border_sides([0.0, 0.0, 1.0, 0.0], c.border_weak)
        .child(row().gap(2.0).center_y()
            .child(IconButton::new(&rune_kit::glyphs::CHEVRON_LEFT).variant(IconButtonVariant::Ghost).control_size(ControlSize::Small).label("Back").help("Back (Esc)").on_press(|s: &mut State| s.go_back()).build(k))
            .child(IconButton::new(&crate::everything::HOME).variant(IconButtonVariant::Ghost).control_size(ControlSize::Small).label("Home").help("Everything (⌘1)").on_press(|s: &mut State| s.go(crate::Screen::Home, crate::View::Everything)).build(k)))
        .child(text(format!("#{n}")).font(k.ty.mono).color(c.text_muted));
    let body = match err {
        None => col().gap(10.0).center()
            .child(row().gap(10.0).center_y().child(Spinner::new().size(16.0).build(k)).child(text(format!("Opening #{n}…")).font(k.ty.ui_medium).color(c.text_strong)))
            .child(small("Reading the PR and its diff from GitHub", k, c.text_faint)),
        Some(e) => col().gap(10.0).center().max_w(560.0)
            .child(text(format!("Couldn't open #{n}")).font(k.ty.ui_medium).color(c.text_strong))
            .child(small(e, k, c.text_muted).wrap())
            .child(Button::new("Try again").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).on_press(move |s: &mut State| {
                s.opening = None;
                s.find_pr(n);
            }).build(k)),
    };
    col().w_full().h_full().fill(c.bg_base).child(bar).child(col().w_full().grow(1.0).center().padding(24.0).child(body))
}

pub fn view(s: &State, k: &Kit, inset: f32) -> El {
    let Some(i) = s.item(s.diff_for) else { return opening(s, k, inset) };
    let kc = k.clone();
    let diff = DiffView::new(|s: &State| &s.diff, |s: &mut State| &mut s.diff)
        .annotation(move |s: &State, a: &Annotation| note(s, a, &kc))
        .on_comment(|s: &mut State, r: LineRange, _: &mut Tx| s.start_comment(r))
        .on_select(|s: &mut State, r: Option<LineRange>, _: &mut Tx| s.line_sel = r)
        // The file at the top of the diff is the one the tree highlights.
        .on_visible_file(|s: &mut State, f: usize| {
            if let Some(p) = s.diff.files().get(f).map(|x| x.path().to_string()) {
                s.files.select(&p);
            }
        })
        .comment_filter(|_, at| at.side == Side::New)
        // While the view builds, only the sticky header asks for its actions (list rows build
        // later), so a call inside that window means a file header is stuck to the top.
        .header_actions(|s: &State, _| {
            if s.sticky_probe.get().is_some() {
                s.sticky_probe.set(Some(true));
            }
            el()
        });
    // The diff is at its top when the first file shows and no header is stuck. This reads the
    // diff's own state each build, so the wheel handler below never sees a stale layout.
    s.sticky_probe.set(Some(false));
    let diff = retune(diff, k).build(s, k);
    let stuck = s.sticky_probe.take() == Some(true);
    s.diff_top.set(!stuck && s.diff.visible_file() == 0);
    let back_up = if !s.show_desc && s.diff.visible_file() == 0 {
        row().w_full().center().pt(8.0).child(Button::new("↑ Description").variant(ButtonVariant::Neutral).control_size(ControlSize::Mini).shortcut("I").on_press(|s: &mut State| s.show_intro()).build(k)).pin(Some(0.0), Some(44.0), Some(0.0), None)
    } else {
        el()
    };
    let band = if s.show_desc { intro(s, i, s.intro_scroll.min(s.intro_h.get()), k) } else { el() };
    // One scroll: down moves the band off first, then the diff; up at the diff's top brings it back.
    let body = col().w_full().grow(1.0).min_h(0.0)
        .on_wheel(|s: &mut State, e: rune::WheelEvent, _: &mut Tx| {
            let h = s.intro_h.get();
            if h <= 0.0 {
                return false;
            }
            if e.dy < 0.0 && s.show_desc {
                s.intro_scroll = (s.intro_scroll - e.dy).min(h);
                if s.intro_scroll >= h {
                    s.show_desc = false;
                }
                return true;
            }
            if e.dy > 0.0 && ((s.show_desc && s.intro_scroll > 0.0) || (!s.show_desc && s.diff_top.get())) {
                if !s.show_desc {
                    s.show_desc = true;
                    s.intro_scroll = h;
                }
                s.intro_scroll = (s.intro_scroll - e.dy).max(0.0);
                return true;
            }
            false
        })
        .child(band)
        .child(col().w_full().grow(1.0).min_h(0.0).child(diff))
        .child(back_up);
    let bar = row().w_full().center().child(review_bar(s, i, k)).pin(Some(0.0), None, Some(0.0), Some(20.0));
    let middle = col().grow(1.0).h_full().min_w(0.0).min_h(0.0).child(body).child(bar);
    col()
        .w_full()
        .h_full()
        .fill(k.c.bg_base)
        .child(top_bar(s, i, k, inset))
        .child(row().w_full().grow(1.0).min_h(0.0).child(files_panel(s, k)).child(middle).child(if s.ask.as_ref().is_some_and(|a| a.pr == i.pr.number) { ask_panel(s, k) } else { side(s, i, k) }))
}

fn when(iso: &str) -> String {
    // 2026-12-08T14:03:11Z → Dec 8
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let m: usize = iso.get(5..7).and_then(|x| x.parse().ok()).unwrap_or(1);
    let d: u32 = iso.get(8..10).and_then(|x| x.parse().ok()).unwrap_or(1);
    format!("{} {d}", months[(m - 1).min(11)])
}

/// The first line worth reading in a bot's comment: no headings marks, HTML or blank lines.
fn gist(body: &str) -> String {
    let clean = clean(body);
    clean
        .lines()
        .map(|l| l.trim().trim_start_matches(['#', '>']).trim().replace("**", ""))
        .find(|l| !l.is_empty() && !l.starts_with('<') && !l.starts_with('|') && !l.starts_with("---") && !l.starts_with("[!"))
        .unwrap_or_default()
        .chars()
        .take(140)
        .collect()
}

fn person(login: &str, k: &Kit) -> El {
    let h = login.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    row().size(20.0, 20.0).radius(10.0).center().fill(rune::oklch(0.55, 0.1, (h % 360) as f32))
        .child(text(login.chars().next().unwrap_or('?').to_uppercase().to_string()).font(k.ty.small_medium).color(rune::Color::WHITE))
}

/// One conversation entry. A person's comment shows in full; a review shows its verdict; a
/// bot's comment is one quiet line with its gist.
fn event(c: &Comment, s: &State, k: &Kit) -> El {
    let col_ = &k.c;
    if is_bot(&c.author) {
        return row().w_full().gap(8.0).center_y().py(2.0)
            .child(el().w(20.0).child(text("⚙").font(k.ty.small).color(col_.text_faint)))
            .child(small(c.author.trim_end_matches("[bot]").to_string(), k, col_.text_muted))
            .child(small(gist(&c.body), k, col_.text_faint).truncate().shrink().grow(1.0))
            .child(small(when(&c.created_at), k, col_.text_faint));
    }
    let (verb, color) = match c.state.as_str() {
        "APPROVED" => ("approved", col_.success.icon),
        "CHANGES_REQUESTED" => ("requested changes", col_.danger.icon),
        "COMMENTED" => ("reviewed", col_.text_muted),
        _ => ("commented", col_.text_muted),
    };
    let head = row().w_full().gap(8.0).center_y()
        .child(person(&c.author, k))
        .child(text(c.author.clone()).font(k.ty.small_medium).color(col_.text_strong))
        .child(small(verb, k, color))
        .child(el().grow(1.0))
        .child(small(when(&c.created_at), k, col_.text_faint));
    let place = if c.state.is_empty() { Place::Conversation } else { Place::Review };
    let head = head.child(edit_button(s, c, place, k));
    let mut e = col().w_full().gap(6.0).child(head);
    if let Some(d) = editing(s, c.id) {
        e = e.child(col().w_full().pl(28.0).child(editor(&d.edit, 4, "Save", k)));
    } else if !c.body.trim().is_empty() {
        e = e.child(col().w_full().pl(28.0).child(comment_md(s, c.id, &c.body, k)));
    }
    e
}

/// The open edit of comment `id`, if you're editing it.
fn editing(s: &State, id: u64) -> Option<&crate::Draft> {
    s.draft.as_ref().filter(|d| d.target == id && matches!(d.kind, DraftKind::Edit(_)))
}

/// Edit, on comments you wrote and aren't already editing.
fn edit_button(s: &State, c: &Comment, place: Place, k: &Kit) -> El {
    if !c.author.eq_ignore_ascii_case(&s.snap.viewer) || editing(s, c.id).is_some() {
        return el();
    }
    let (id, body) = (c.id, c.body.clone());
    Button::new("Edit").variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).on_press(move |s: &mut State| s.start_edit(place, id, body.clone())).build(k)
}

/// A draft's text box with Cancel and its send button; nothing goes to GitHub before ⌘Enter.
fn editor(edit: &rune::TextEdit, rows: usize, send: &str, k: &Kit) -> El {
    col().w_full().gap(8.0)
        .child(TextArea::new(edit).width(None).rows(rows).on_edit(|s: &mut State| &mut s.draft.as_mut().unwrap().edit).build(k))
        .child(row().w_full().gap(8.0)
            .child(el().grow(1.0))
            .child(Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).shortcut("Esc").on_press(|s: &mut State| s.discard_draft()).build(k))
            .child(Button::new(send).variant(ButtonVariant::Contrast).control_size(ControlSize::Small).shortcut("⌘↵").on_press(|s: &mut State| s.send_draft()).build(k)))
}

/// Video links in a PR body: GitHub's bare attachment lines (how it embeds a dropped video),
/// `<video src>` tags, and links to .mp4, .mov or .webm files.
pub fn video_urls(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in body.lines().map(str::trim) {
        let u = if l.starts_with("https://github.com/user-attachments/assets/") && !l.contains(' ') {
            Some(l.to_string())
        } else if let Some(a) = l.find("<video") {
            l[a..].split("src=\"").nth(1).and_then(|r| r.split('"').next()).map(String::from)
        } else {
            l.split(|c: char| c.is_whitespace() || c == '(' || c == ')').find(|w| w.starts_with("https://") && [".mp4", ".mov", ".webm"].iter().any(|e| w.to_lowercase().ends_with(e))).map(String::from)
        };
        if let Some(u) = u.filter(|u| u.starts_with("https://") && !out.contains(u)) {
            out.push(u);
        }
    }
    out
}

/// A PR body as Markdown, with each video line played in place. A bare attachment link that
/// turns out to be a picture stays a link: GitHub uses the same address for both.
fn body_view(s: &State, body: &str, k: &Kit) -> El {
    let c = &k.c;
    let videos = video_urls(body);
    let md = |text: String| {
        let images = s.images.clone();
        Markdown::new(text)
            .images(move |src| images.get(src).cloned())
            // A click opens the picture large in a floating window.
            .image_frame(|e, f| {
                let src = f.src.to_string();
                e.help("Click to enlarge").on_press(move |s: &mut State| s.media = Some(src.clone()))
            })
            .on_link(|_: &mut State, url: &str| baton_core::act::open(url))
            .build(k)
    };
    let mut out = col().w_full().gap(12.0);
    let mut chunk = String::new();
    for line in body.lines() {
        let Some(url) = videos.iter().find(|u| line.contains(u.as_str())) else {
            chunk.push_str(line);
            chunk.push('\n');
            continue;
        };
        if !chunk.trim().is_empty() {
            out = out.child(md(std::mem::take(&mut chunk)));
        }
        chunk.clear();
        out = out.child(match s.videos.get(url) {
            Some(Some(p)) => {
                let (w, h) = p.natural_size().unwrap_or((16, 9));
                let toggle = |p: &rune::Player| { let p = p.clone(); move |_: &mut State| if p.is_playing() { p.pause() } else { p.play() } };
                // A click on the picture opens it large and plays it; the controls stay below.
                let (open, play) = (url.clone(), p.clone());
                col().w_full().max_w(760.0).gap(6.0)
                    .child(el().w_full().h(760.0 * h as f32 / w.max(1) as f32).radius(k.radius.md).fill(c.layer_01).video(p, rune::SurfaceFit::Fit)
                        .cursor(rune::Cursor::ZoomIn).help("Click to enlarge")
                        .on_press(move |s: &mut State| {
                            s.media = Some(open.clone());
                            play.play();
                        }))
                    .child(video_controls(p, url, toggle(p), k))
            }
            Some(None) => {
                let u = url.clone();
                row().child(Button::new("Open video").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).on_press(move |_: &mut State| baton_core::act::open(&u)).build(k))
            }
            None => row().gap(8.0).center_y().child(Spinner::new().size(12.0).build(k)).child(small("Loading video…", k, c.text_muted)),
        });
    }
    if !chunk.trim().is_empty() {
        out = out.child(md(chunk));
    }
    out
}

/// A description image or video, large in a floating window over the PR page. Esc, the close
/// button or a click outside closes it; a video keeps its controls and Space plays or pauses.
pub fn media_viewer(s: &State, k: &Kit, win: [f32; 2], layer: &mut Vec<El>) {
    let c = &k.c;
    let Some(url) = s.media.clone() else { return };
    let (w, h) = ((win[0] * 0.9).max(480.0), (win[1] * 0.9).max(360.0));
    let body = match (s.videos.get(&url), s.images.get(&url)) {
        (Some(Some(p)), _) => {
            let toggle = { let p = p.clone(); move |_: &mut State| if p.is_playing() { p.pause() } else { p.play() } };
            let click = toggle.clone();
            col().w_full().h_full().gap(10.0)
                .child(el().w_full().grow(1.0).min_h(0.0).radius(k.radius.md).fill(rune::Color::BLACK).video(p, rune::SurfaceFit::Fit).on_press(click))
                .child(video_controls(p, &url, toggle, k))
        }
        (_, Some(img)) => el().w_full().h_full().pixels_fit(&img.pixels(), rune::SurfaceFit::Fit),
        _ => small("This picture didn't load.", k, c.text_muted),
    };
    let open = url.clone();
    let footer = row().w_full().gap(14.0).center_y()
        .child(crate::home::key_hint("Esc", k)).child(small("close", k, c.text_faint))
        .child(if s.videos.contains_key(&url) { row().gap(6.0).center_y().child(crate::home::key_hint("Space", k)).child(small("play or pause", k, c.text_faint)) } else { el() })
        .child(el().grow(1.0))
        .child(Button::new("Open in browser").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |_: &mut State| baton_core::act::open(&open)).build(k));
    rune_kit::Dialog::new("media", if s.videos.contains_key(&url) { "Video" } else { "Image" })
        .open(true)
        .width(w)
        .height(h)
        .body_padded(true)
        .body_scrollable(false)
        .child(body)
        .footer(footer)
        .on_close(|s: &mut State| s.media = None)
        .build(k, layer);
}

/// Play or pause, a seek bar, the time played and left, and mute. Dragging previews with a
/// fast seek and lands on the exact frame on release.
fn video_controls(p: &rune::Player, url: &str, toggle: impl Fn(&mut State) + 'static, k: &Kit) -> El {
    let c = &k.c;
    let dur = p.duration().filter(|d| *d > 0.0).unwrap_or(0.0);
    let at = p.time().clamp(0.0, dur);
    let clock = |t: f64| { let t = t.round() as u64; format!("{}:{:02}", t / 60, t % 60) };
    let (seek, mute) = (p.clone(), p.clone());
    let muted = p.muted();
    let silent = p.has_sound() == Some(false);
    row().w_full().gap(10.0).center_y()
        .child(Button::new(if p.is_playing() { "Pause" } else { "Play" }).variant(ButtonVariant::Neutral).control_size(ControlSize::Small).on_press(toggle).build(k))
        .child(small(&format!("{} / {}", clock(at), clock(dur)), k, c.text_muted))
        .child(Slider::new(format!("seek-{url}"), at as f32).range(0.0..=dur.max(0.001) as f32).label("Seek").hide_label().control_size(ControlSize::Small)
            .on_change(move |_: &mut State, v, done| if done { seek.seek(v as f64) } else { seek.seek_fast(v as f64) }).build(k).grow(1.0))
        .child(small(&format!("{} left", clock(dur - at)), k, c.text_faint))
        .child(if silent {
            small("No sound", k, c.text_faint)
        } else {
            Button::new(if muted { "Unmute" } else { "Mute" }).variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(move |_: &mut State| mute.set_muted(!mute.muted())).build(k)
        })
}

/// The PR's conversation in time order. A run of comments from one bot folds into one line.
fn conversation(s: &State, k: &Kit) -> El {
    let c = &k.c;
    let Some(d) = s.detail.as_ref().filter(|d| d.pr == s.diff_for) else {
        return small("Loading the conversation…", k, c.text_faint);
    };
    // Record where each item sat last frame, from the band's top, for the Comments tab.
    if let Some(top) = rune::memo::layout("pr-intro") {
        let mut at = s.conv_at.borrow_mut();
        at.clear();
        for id in d.conversation.iter().map(|x| x.id).chain(d.comments.iter().filter(|x| x.reply_to == 0).map(|x| x.id)) {
            if let Some(r) = rune::memo::layout(&format!("conv-{id}")) {
                at.insert(id, r[1] - top[1]);
            }
        }
    }
    // A run of comments from one bot folds into one line: how many, and the latest one's gist.
    let mut items: Vec<(String, El)> = Vec::new();
    let mut run: Vec<&Comment> = Vec::new();
    let flush = |run: &mut Vec<&Comment>, items: &mut Vec<(String, El)>| {
        if let Some(last) = run.last().copied() {
            let e = if run.len() == 1 {
                event(last, s, k)
            } else {
                row().w_full().gap(8.0).center_y().py(2.0)
                    .child(el().w(20.0).child(text("⚙").font(k.ty.small).color(c.text_faint)))
                    .child(small(format!("{} · {} comments", last.author.trim_end_matches("[bot]"), run.len()), k, c.text_muted))
                    .child(small(format!("latest: {}", gist(&last.body)), k, c.text_faint).truncate().shrink().grow(1.0))
                    .child(small(when(&last.created_at), k, c.text_faint))
            };
            items.push((run[0].created_at.clone(), e.key(format!("conv-{}", run[0].id))));
            run.clear();
        }
    };
    for x in &d.conversation {
        if is_bot(&x.author) && run.last().is_some_and(|r| r.author == x.author) {
            run.push(x);
            continue;
        }
        flush(&mut run, &mut items);
        if is_bot(&x.author) {
            run.push(x);
        } else {
            items.push((x.created_at.clone(), event(x, s, k).key(format!("conv-{}", x.id))));
        }
    }
    flush(&mut run, &mut items);
    // Line threads the diff can't place: a later push outdated them, or their file left the
    // PR. GitHub shows these in its conversation too, so they aren't lost.
    for top in d.comments.iter().filter(|x| x.reply_to == 0 && !placed(s, x) && (s.show_bots || human_thread(x, &d.comments))) {
        let (head, body) = thread(s, top, &d.comments, k);
        let file = top.path.rsplit('/').next().unwrap_or(&top.path);
        let card = col().w_full().gap(8.0).padding(12.0).radius(k.radius.md).fill(c.layer_01).border(1.0, c.border_weak)
            .child(row().w_full().gap(8.0).center_y()
                .child(Badge::new("Outdated").variant(BadgeVariant::Subtle).build(k))
                .child(text(format!("{file}:{}", top.original_line)).font(k.ty.mono).color(c.text_muted).truncate().shrink()))
            .child(head)
            .child(body);
        items.push((top.created_at.clone(), card.key(format!("conv-{}", top.id))));
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    if items.is_empty() {
        return small("No comments yet.", k, c.text_faint);
    }
    let mut out = col().w_full().gap(14.0);
    for (_, e) in items {
        out = out.child(e);
    }
    out
}

