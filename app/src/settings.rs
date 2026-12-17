//! Settings: how Baton looks, who writes briefs, and your sections. A nav on the left, and
//! each page a few cards of rows: what the setting is on the left, its dropdown on the right.

use baton_core::db;
use rune::{Color, El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Select, SelectOption, Switch, TextArea, TextInput};

use crate::{State, small, theme};

pub const TABS: [&str; 5] = ["Appearance", "Briefs", "Sections", "Everything", "Repository"];

/// A dropdown whose open state lives in `State::open_select` under `key`.
fn dropdown(s: &State, k: &Kit, layer: &mut Vec<El>, key: &'static str, opts: Vec<(String, String)>, current: &str, f: impl Fn(&mut State, &str, &mut Tx) + Clone + 'static) -> El {
    let options: Vec<SelectOption> = opts.into_iter().map(|(id, label)| SelectOption::new(id, label)).collect();
    Select::options(key, options)
        .current(Some(current))
        .width(240.0)
        .menu_width(280.0)
        .open(s.open_select.as_deref() == Some(key))
        .on_toggle(move |s: &mut State| s.open_select = if s.open_select.as_deref() == Some(key) { None } else { Some(key.to_string()) })
        .on_close(|s: &mut State| s.open_select = None)
        .on_choose(move |s: &mut State, id: &str, tx: &mut Tx| {
            s.open_select = None;
            f(s, id, tx)
        })
        .build(k, layer)
}

/// One setting: its name and what it does on the left, its control on the right.
fn setting(title: &str, desc: &str, control: El, k: &Kit) -> El {
    let c = &k.c;
    row().w_full().py(14.0).gap(24.0).center_y()
        .child(col().grow(1.0).shrink().min_w(0.0).gap(3.0)
            .child(text(title.to_owned()).font(k.ty.ui_medium).color(c.text_strong))
            .child(if desc.is_empty() { el() } else { text(desc.to_owned()).font(k.ty.text_small).color(c.text_muted).wrap() }))
        .child(control)
}

/// A titled card of rows with hairlines between them.
fn card(title: &str, rows: Vec<El>, k: &Kit) -> El {
    let c = &k.c;
    let n = rows.len();
    let mut inner = col().w_full();
    for (i, r) in rows.into_iter().enumerate() {
        inner = inner.child(r);
        if i + 1 < n {
            inner = inner.child(el().w_full().h(1.0).fill(c.border_weak));
        }
    }
    col().w_full().gap(10.0)
        .child(text(title.to_owned()).font(k.ty.small_medium).color(c.text_muted))
        .child(col().w_full().px(18.0).radius(k.radius.lg).fill(c.layer_01).border(1.0, c.border_base).child(inner))
}

fn appearance(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let themes = theme::themes().into_iter().map(|t| (t.0.to_string(), t.1.to_string())).collect();
    let theme_pick = dropdown(s, k, layer, "theme", themes, &s.theme, |s: &mut State, id: &str, _: &mut Tx| {
        s.theme = id.to_string();
        db::set_setting("theme", id);
    });
    let modes = [("system", "Match macOS"), ("dark", "Dark"), ("light", "Light")].map(|(a, b)| (a.to_string(), b.to_string())).to_vec();
    let mode_pick = dropdown(s, k, layer, "scheme", modes, &s.scheme, |s: &mut State, id: &str, tx: &mut Tx| {
        s.scheme = id.to_string();
        db::set_setting("scheme", id);
        tx.set_color_scheme(crate::scheme(id));
    });
    let fonts = theme::FONTS.iter().map(|f| (f.0.to_string(), f.1.to_string())).collect();
    let font_pick = dropdown(s, k, layer, "font", fonts, &s.font, |s: &mut State, id: &str, tx: &mut Tx| {
        if let Some(f) = theme::FONTS.iter().find(|f| f.0 == id) {
            s.font = f.0.into();
            db::set_setting("font", f.0);
            tx.set_font_families(f.2, f.3);
        }
    });
    let sizes = theme::SIZES.iter().map(|z| (z.1.to_string(), z.0.to_string())).collect();
    let size_pick = dropdown(s, k, layer, "size", sizes, &s.text_size.to_string(), |s: &mut State, id: &str, _: &mut Tx| {
        s.text_size = id.parse().unwrap_or(1.0);
        db::set_setting("text_size", id);
    });
    let long = [("scroll", "Scroll sideways"), ("wrap", "Wrap")].map(|(a, b)| (a.to_string(), b.to_string())).to_vec();
    let wrap = db::setting("wrap").unwrap_or_else(|| "scroll".into());
    let wrap_pick = dropdown(s, k, layer, "wrap", long, &wrap, |s: &mut State, id: &str, _: &mut Tx| {
        db::set_setting("wrap", id);
        s.diff.set_wrap(id == "wrap");
    });
    col().w_full().gap(28.0)
        .child(card("Look", vec![
            setting("Theme", "Baton is the default. OpenCode comes from Rune; the rest are classic editor palettes.", theme_pick, k),
            setting("Appearance", "Light, dark, or whatever macOS is set to.", mode_pick, k),
        ], k))
        .child(card("Text", vec![
            setting("Font", "The interface font and the code font.", font_pick, k),
            setting("Text size", "⌘= and ⌘- still zoom the whole window.", size_pick, k),
        ], k))
        .child(card("Diff", vec![
            setting("Long lines", "Scroll sideways with shift-wheel or the trackpad, or wrap them. W flips it in a PR.", wrap_pick, k),
        ], k))
}

fn briefs(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let (provider, model) = baton_core::brief_model();
    let provs = [("amp", "Amp"), ("claude", "Claude Code"), ("off", "Off")].map(|(a, b)| (a.to_string(), b.to_string())).to_vec();
    let prov_pick = dropdown(s, k, layer, "provider", provs, &provider, |s: &mut State, id: &str, _: &mut Tx| {
        db::set_setting("brief_provider", id);
        let m = if id == "claude" { baton_core::CLAUDE_MODELS[0].0 } else { baton_core::AMP_MODELS[0].0 };
        db::set_setting("brief_model", m);
        s.model_edit = rune::TextEdit::new(m.to_string());
    });
    let mut rows = vec![setting(
        "Who writes briefs",
        "Briefs run on your own PRs and on PRs by people in your sections, once per pushed commit, in Baton's own copy of the repo.",
        prov_pick,
        k,
    )];
    if provider != "off" {
        let list = if provider == "claude" { baton_core::CLAUDE_MODELS } else { baton_core::AMP_MODELS };
        let mut models: Vec<(String, String)> = list.iter().map(|(v, n)| (v.to_string(), n.to_string())).collect();
        if !models.iter().any(|m| m.0 == model) {
            models.push((model.clone(), model.clone()));
        }
        let model_pick = dropdown(s, k, layer, "model", models, &model, |s: &mut State, id: &str, _: &mut Tx| {
            db::set_setting("brief_model", id);
            s.model_edit = rune::TextEdit::new(id.to_string());
        });
        rows.push(setting("Model", "Sonnet is the default. Opus is thorough but slow and costly for briefs.", model_pick, k));
        let custom = TextInput::new(&s.model_edit)
            .placeholder(if provider == "claude" { "sonnet, or a full model name" } else { "provider/model" })
            .width(Some(240.0))
            .on_edit(|s: &mut State| &mut s.model_edit)
            .on_change(|s: &mut State, _: &mut Tx| {
                let m = s.model_edit.text.trim().to_string();
                if !m.is_empty() {
                    db::set_setting("brief_model", &m);
                }
            })
            .build(k);
        rows.push(setting("Another model", if provider == "claude" { "Passed to claude --model." } else { "Any Amp model, as provider/name, passed to amp -m." }, custom, k));
    }
    let rules = TextArea::new(&s.rules_edit)
        .width(None)
        .rows(5)
        .placeholder(baton_core::DEFAULT_RULES)
        .on_edit(|s: &mut State| &mut s.rules_edit)
        .on_change(|s: &mut State, _: &mut Tx| db::set_setting("review_rules", s.rules_edit.text.trim()))
        .build(k);
    let rules = col().w_full().py(14.0).gap(10.0)
        .child(col().gap(3.0)
            .child(text("Review rules").font(k.ty.ui_medium).color(k.c.text_strong))
            .child(text("What always needs a person. The brief's call (Safe to approve, Skim it, Read it) follows these. You can point at your repo's own guide, for example \"Read `git show main:docs/review.md` and apply it.\"").font(k.ty.text_small).color(k.c.text_muted).wrap()))
        .child(rules);
    rows.push(rules);
    col().w_full().gap(28.0).child(card("Briefs", rows, k))
}

/// The repo Baton follows, your clone of it, and where review asks go.
fn repository(s: &State, k: &Kit) -> El {
    let field = |edit: &rune::TextEdit, placeholder: &str, on_edit: fn(&mut State) -> &mut rune::TextEdit, key: &'static str| {
        TextInput::new(edit)
            .placeholder(placeholder)
            .width(Some(280.0))
            .on_edit(on_edit)
            .on_change(move |s: &mut State, _: &mut Tx| {
                let v = on_edit(s).text.trim().trim_start_matches('#').to_string();
                db::set_setting(key, &v);
            })
            .build(k)
    };
    let repo = field(&s.repo_edit, "owner/name", |s| &mut s.repo_edit, "repo");
    let clone = field(&s.checkout_edit, "~/code/my-repo", |s| &mut s.checkout_edit, "checkout");
    let channel = field(&s.slack_edit, "team-reviews", |s| &mut s.slack_edit, "slack_channel");
    col().w_full().gap(28.0)
        .child(card("GitHub", vec![
            setting("Repository", "The GitHub repo whose PRs Baton follows, as owner/name. Left empty, Baton uses your clone's origin. ⌘R syncs it.", repo, k),
            setting("Local clone", "Optional. Baton borrows its git objects, so the first sync downloads less. Baton never changes it.", clone, k),
        ], k))
        .child(card("Slack", vec![
            setting("Review channel", "Where a review ask goes when you press ⌘↵. Baton posts as you through mcporter's Slack sign-in.", channel, k),
        ], k))
}

fn pill(label: String, k: &Kit, remove: impl Fn(&mut State) + 'static) -> El {
    let c = &k.c;
    row().h(26.0).pl(10.0).pr(2.0).gap(4.0).center_y().radius(13.0).fill(c.layer_03).border(1.0, c.border_base)
        .child(text(label).font(k.ty.small_medium).color(c.text_strong))
        .child(Button::new("×").variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).on_press(remove).build(k))
}

fn sections(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let c = &k.c;
    let opts: Vec<(String, String)> = s.sections.iter().enumerate().map(|(i, x)| (i.to_string(), format!("{} · {}", x.name, x.members.len()))).collect();
    let mut head = row().w_full().gap(10.0).center_y();
    if !opts.is_empty() {
        head = head.child(dropdown(s, k, layer, "section", opts, &s.editing.to_string(), |s: &mut State, id: &str, _: &mut Tx| s.edit_section(id.parse().unwrap_or(0))));
    }
    head = head.child(el().grow(1.0)).child(Button::new("New section").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).on_press(|s: &mut State| s.new_section()).build(k));
    let Some(sec) = s.sections.get(s.editing) else {
        return col().w_full().gap(16.0).child(head).child(small("Make a section to follow a group of people's PRs.", k, c.text_muted));
    };
    let name = TextInput::new(&s.sec_name)
        .width(Some(240.0))
        .on_edit(|s: &mut State| &mut s.sec_name)
        .on_change(|s: &mut State, _: &mut Tx| {
            let n = s.sec_name.text.trim().to_string();
            if let Some(x) = s.sections.get_mut(s.editing) {
                x.name = if n.is_empty() { "Untitled".into() } else { n };
            }
            s.save_sections(false);
        })
        .build(k);
    let mut people = row().w_full().gap(6.0).flex_wrap();
    for m in &sec.members {
        let who = m.clone();
        people = people.child(pill(m.clone(), k, move |s: &mut State| s.remove_member(&who)));
    }
    if sec.members.is_empty() {
        people = people.child(small("Nobody yet", k, c.text_muted));
    }
    let add = row().gap(8.0).center_y()
        .child(TextInput::new(&s.member_add).placeholder("GitHub login").width(Some(180.0)).on_edit(|s: &mut State| &mut s.member_add).build(k))
        .child(Button::new("Add").variant(ButtonVariant::Neutral).control_size(ControlSize::Small).on_press(|s: &mut State| s.add_member()).build(k));
    let teams: Vec<(String, String)> = s.teams.iter().map(|(slug, n)| (slug.clone(), n.clone())).collect();
    let team_pick = if teams.is_empty() {
        small("Loading your GitHub teams…", k, c.text_muted)
    } else {
        dropdown(s, k, layer, "team", teams, "", |s: &mut State, id: &str, _: &mut Tx| s.import_team(id))
    };
    col().w_full().gap(28.0)
        .child(head)
        .child(card("Section", vec![
            setting("Name", "How it shows in the sidebar.", name, k),
            setting("Add a person", "Their open PRs show here, with briefs. A change syncs right away.", add, k),
            setting("Add a GitHub team", "Adds everyone in it; remove people after.", team_pick, k),
            col().w_full().py(14.0).gap(10.0).child(text(format!("People · {}", sec.members.len())).font(k.ty.ui_medium).color(c.text_strong)).child(people),
        ], k))
        .child(row().child(Button::new("Delete section").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(|s: &mut State| s.delete_section()).build(k)))
}

/// The Everything view's groups: name, order, and what each shows.
fn everything(s: &State, k: &Kit) -> El {
    use baton_core::sections::Rule;
    let c = &k.c;
    let mut rows = Vec::new();
    let n = s.groups.len();
    for (i, g) in s.groups.iter().enumerate() {
        let takes = match &g.rule {
            Rule::Mine => "Your PRs, by workstream".to_string(),
            Rule::Section(id) => format!("PRs by people in {}", s.sections.iter().find(|x| &x.id == id).map_or("a section", |x| x.name.as_str())),
            Rule::ReviewRequests => "Review requests from anyone not in a group above".to_string(),
            Rule::Rest => "Whatever no group above took".to_string(),
        };
        let name = TextInput::new(&s.group_names[i])
            .width(Some(220.0))
            .on_edit(move |s: &mut State| &mut s.group_names[i])
            .on_change(move |s: &mut State, _: &mut Tx| {
                let t = s.group_names[i].text.trim().to_string();
                if let Some(g) = s.groups.get_mut(i) {
                    g.name = if t.is_empty() { "Untitled".into() } else { t };
                }
                s.save_groups();
            })
            .build(k);
        let switch = |label: &str, on: bool, f: fn(&mut baton_core::sections::Group)| {
            row().gap(6.0).center_y()
                .child(Switch::new(on).control_size(ControlSize::Small).on_toggle(move |s: &mut State| {
                    if let Some(g) = s.groups.get_mut(i) {
                        f(g);
                    }
                    s.save_groups();
                }).build(k))
                .child(small(label.to_owned(), k, c.text_muted))
        };
        let order = row().gap(2.0)
            .child(Button::new("↑").variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).disabled(i == 0).on_press(move |s: &mut State| s.move_group(i, true)).build(k))
            .child(Button::new("↓").variant(ButtonVariant::Ghost).control_size(ControlSize::Mini).disabled(i + 1 == n).on_press(move |s: &mut State| s.move_group(i, false)).build(k));
        rows.push(
            col().w_full().py(14.0).gap(10.0)
                .child(row().w_full().gap(12.0).center_y()
                    .child(text(format!("{}", i + 1)).font(k.ty.mono).color(c.text_faint).w(16.0))
                    .child(name)
                    .child(small(takes, k, c.text_muted).truncate().shrink().grow(1.0))
                    .child(order))
                .child(row().gap(18.0).pl(28.0)
                    .child(switch("Hide", g.hidden, |g| g.hidden = !g.hidden))
                    .child(switch("Only your move", g.only_yours, |g| g.only_yours = !g.only_yours))
                    .child(switch("Hide drafts", g.hide_drafts, |g| g.hide_drafts = !g.hide_drafts))),
        );
    }
    col().w_full().gap(16.0)
        .child(small("Everything shows these groups top to bottom, and J / K walks them in that order. Each PR goes to the first group that takes it, so a pod PR that asks for your review stays with the pod. A hidden group still takes its PRs, so they don't fall into Everything else.", k, c.text_muted).wrap())
        .child(card("Groups", rows, k))
        .child(row().child(Button::new("Reset to default").variant(ButtonVariant::Ghost).control_size(ControlSize::Small).on_press(|s: &mut State| s.reset_groups()).build(k)))
}

pub fn view(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let c = &k.c;
    let mut nav = col().w(200.0).gap(2.0).child(text("Settings").font(k.ty.body_medium).color(c.text_strong).px(10.0).pb(12.0));
    for (i, t) in TABS.iter().enumerate() {
        let on = i == s.settings_tab;
        nav = nav.child(
            row().w_full().h(32.0).px(10.0).center_y().radius(k.radius.md)
                .fill(if on { c.layer_02 } else { Color::TRANSPARENT })
                .hover_fill(c.hover)
                .on_press(move |s: &mut State| s.open_settings(i))
                .child(text(t.to_string()).font(if on { k.ty.ui_medium } else { k.ty.ui }).color(if on { c.text_strong } else { c.text_muted })),
        );
    }
    let body = match s.settings_tab {
        1 => briefs(s, k, layer),
        2 => sections(s, k, layer),
        3 => everything(s, k),
        4 => repository(s, k),
        _ => appearance(s, k, layer),
    };
    let page = col().w_full().max_w(720.0).gap(20.0)
        .child(text(TABS[s.settings_tab.min(TABS.len() - 1)]).font(k.ty.body_medium).color(c.text_strong))
        .child(body);
    row().grow(1.0).h_full().min_w(0.0).min_h(0.0).fill(c.bg_base)
        .child(col().h_full().padding(28.0).pt(40.0).border_sides([0.0, 1.0, 0.0, 0.0], c.border_weak).child(nav))
        .child(col().grow(1.0).h_full().min_w(0.0).min_h(0.0).scroll(ScrollSpec::default()).child(col().w_full().padding(40.0).items_center().child(page)))
}
