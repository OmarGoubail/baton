<p align="center"><img src="assets/icon.png" width="128" alt="Baton icon"></p>

<h1 align="center">Baton</h1>

<p align="center"><b>Baton is a fast Mac app for PR review. It shows your PRs under the agent threads that wrote them.</b></p>

For each PR, Baton shows **who has the ball now**. The ball is with one of these: you, an agent, CI, a reviewer, the PR below it in a stack, or nobody. You press one key to pass the ball on.

![Everything](docs/media/everything.png)

> All screenshots and clips use demo data. The PRs, people and code are not real. Run the demo with `BATON_DEMO=1`.

## Why Baton

An agent thread can open many PRs, often as a stack. GitHub and Graphite show the PRs. They do not show the thread that opened each PR. They do not show the merge order or the next step for each PR. Also, your teammates open PRs faster than you can read them.

Baton follows five rules:

1. **Who has the ball comes first.** Baton shows it before the title, the number and the checks.
2. **Threads organize the PRs. GitHub keeps the record.** Baton puts each PR under the Amp or Claude Code thread that owns it.
3. **Baton sends nothing until you press ⌘↵.** Slack messages, comments, reviews, merges, closes, description edits and thread messages stay as drafts until then.
4. **Read the brief first. Then read the diff where the brief points.** Each teammate PR gets a short AI brief. The brief gives one of three calls: *Safe to approve*, *Skim it* or *Read it*.
5. **Baton must be instant.** Baton prepares each diff before you open the PR. A PR opens in one frame.

## Tour

![Move through the home screen with J and K, peek with Space, and change views with ⌘1 to ⌘6](docs/media/tour.gif)

### Everything shows your work by workstream

A workstream is one agent thread. The PRs of a workstream show as a stack, from top to bottom, as in Graphite. The top PR is first. The PR that merges first is last. Below it is the branch that the stack merges into.

Each row shows icons for CI, reviews, conflicts and comments. Baton tints the PR that holds up the stack. That PR has one button for its next step, for example:

- **Ask thread to rebase**
- **Send failures to thread**
- **Send comments to thread**

**Your move** (⌘2) shows only the PRs that wait on you. **Waiting on reviewers**, **Agents working** and **Ready to merge** use ⌘3, ⌘4 and ⌘5.

Press **Space** to open the selected PR in a floating pane. The pane shows the brief, the description and the thread. Press J or K to go to the next or previous PR. The pane stays open.

![Peek](docs/media/peek.png)

### Your pod: know what your team does

A section, for example **Platform team**, shows all open PRs from its members. Each PR has an AI brief. The brief follows your review rules. By default, a PR that changes migrations, auth, billing, CI, secrets, personal data or bulk writes always gets *Read it*. You can change the rules in Settings.

You can add, rename and change sections and their members in Settings. You can also select the sections that show on Everything.

![Platform team](docs/media/pod.png)

### The PR page shows the description, the conversation and the diff in one scroll

![Open a PR, scroll from the description into the diff, move by hunk with J, and open the review card](docs/media/pr.gif)

- **Description.** Baton shows Markdown, images, Mermaid diagrams and GitHub videos. Videos have play, seek and time left. Click **Edit** to change the description.
- **Conversation.** The conversation is below the description. It includes outdated review threads. You can add a comment. You can edit your own comments.
- **File tree.** The tree shows only the folders with changes. It highlights the file that you read now. Click a file to go to it in the diff.
- **Side panel.** The panel shows the checks and the failures, the reviewers, the labels, the brief and the stack.
- **Comments tab.** The side panel has a Comments tab. It lists all comments on the PR. Click a comment to go to it in the diff or in the conversation.
- **Review bar.** A bar floats over the diff. It has **Review**, **Request changes**, **Approve** and **Merge**. When the PR is not ready, **Merge** changes to **Merge when CI passes**. On your own PRs, the bar also has **Close**.

![PR page](docs/media/pr.png)

The brief points to lines to look at. Each point shows as a note below its line in the diff. Press **⌘L** to ask about the selected lines, the file or the full PR. The chat is private. Its answers cite lines. Click a cited line to go to it.

![Brief notes in the diff and the Ask panel](docs/media/ask.png)

Baton merges with the GitHub squash or rebase. It merges only after you press ⌘↵.

![Merge draft](docs/media/pr-merge.png)

### Find a PR with ⌘K

Type a number, a title, an author or a branch. You can also paste a GitHub, Graphite or `baton://` link. If Baton does not track the PR, Baton gets it from GitHub and opens it.

![Find a PR with ⌘K](docs/media/find.gif)

### Workstreams: see what the agent did

A workstream starts with a catch-up card. The card shows:

- What the agent does now.
- If the agent works or waits for you.
- Your last message.
- What the agent wrote after your last message.

Press **M** to reply to the thread. You stay in Baton.

![Workstream catch-up](docs/media/workstream.png)

### Copy PRs for Slack

**⌘C** copies the PR below the pointer. **⌘⇧C** copies its full stack, from the bottom PR up. Each line has links that work in Slack:

> #1209 GitHub Graphite Baton +21/-0 — Rate-limit API keys per minute by plan

### Keys

Press **?** on a screen to see its keys. Hold **⌘** to see the number or letter of each view and workstream.

![Keys](docs/media/help.png)

| Key | Action |
| --- | --- |
| J / K | Go to the next or previous PR. On a PR page, go to the next or previous hunk. |
| ↵ / double-click | Open the PR. |
| Space | Open the selected PR in a floating pane. |
| D | Write a draft of the next step. |
| ⌘↵ / Esc | Send the draft. / Discard the draft. |
| ⌘1 – ⌘5 | Go to Everything, Your move, Waiting on reviewers, Agents working or Ready to merge. |
| ⌘6 – ⌘9 | Go to a section. |
| ⌘ + letter | Go to a workstream. |
| ⌘K | Find a PR. |
| ⌘C / ⌘⇧C | Copy the PR. / Copy its full stack. |
| R / A / N | Comment, approve or request changes. |
| M | Merge the PR, or merge when CI passes. On a workstream, reply to the thread. |
| C | Comment on the selected lines. |
| ⌘L | Ask about the lines, the file or the PR. |
| I | Show or hide the description. |
| T / W | Show files as a tree or a list. / Wrap long lines. |
| S | Show the stack and move along it. |
| Esc, mouse Back / Forward | Go back or forward. |
| ⌘= / ⌘- / ⌘0 | Zoom in, zoom out, reset. |
| ⌘, | Open Settings. |

### Settings and themes

In Settings, you can select:

- The repository, your local clone and the Slack review channel.
- The theme: the Baton theme, the OpenCode theme or a classic editor theme.
- Light mode, dark mode or the macOS setting.
- The font, the text size and the wrap of long lines.
- The tool that writes briefs (Amp, Claude Code or none), the model and the review rules.
- Your sections and the layout of Everything.

<p>
<img src="docs/media/settings.png" width="49%" alt="Repository settings">
<img src="docs/media/light.png" width="49%" alt="Light mode">
</p>

## Agents can use Baton

The `baton` command gives your agents the same data that you see:

```sh
baton next --json      # PRs that wait on you, in order
baton pr 1209 --json   # one PR: who has the ball, its thread, the next step
baton pod --json       # the open PRs of your pod
baton brief 1209       # the AI brief of a PR
baton thread T-…       # what happened in a thread
baton claim 1209 1215
baton set repo owner/name
```

`baton claim` links PRs to the agent thread that opened them. It adds the label `pr-<number>` to the Amp thread. Add this line to your agent guidance. Then each PR that an agent opens goes into the correct workstream:

```md
Right after you open a pull request, run `baton claim <number>` with every PR number you opened.
```

If no thread claims a PR, Baton uses the thread that names the PR branch most often. All PRs in a stack stay in the same workstream.

## Try the demo

The demo needs no GitHub account. It shows made-up PRs and sends nothing.

1. Build and install Baton (see Install below).
2. Start the demo:

   ```sh
   BATON_DEMO=1 ~/Applications/Baton.app/Contents/MacOS/Baton
   ```

## Install

Baton runs on macOS 14 or later. It follows one GitHub repo at a time.

You must have:

- [Rust](https://rustup.rs). The file `rust-toolchain.toml` sets the version.
- [GitHub CLI](https://cli.github.com). Sign in with `gh auth login`.
- [Amp](https://ampcode.com) or [Claude Code](https://claude.com/claude-code), signed in. Briefs, Ask and thread links use it.
- Optional: [mcporter](https://github.com/steipete/mcporter), signed in to Slack. Baton uses it to send review requests to Slack.

To install Baton:

1. Clone the repo:

   ```sh
   git clone https://github.com/OmarGoubail/baton ~/dev/baton
   ```

2. Build and install the app:

   ```sh
   cd ~/dev/baton
   scripts/mac-bundle.sh
   ```

3. Open the app:

   ```sh
   open ~/Applications/Baton.app
   ```

4. In **Settings → Repository**, type the repo as `owner/name`. Then press ⌘R to sync.

The script builds Baton. It puts `Baton.app` in `~/Applications` and `baton` in `~/.local/bin`. To update Baton, run the script again.

Baton keeps its database and a git mirror of each repo in `~/Library/Application Support/Baton`. If you have a local clone of the repo, type its folder in **Local clone**. Baton then uses the objects of your clone, and the first sync is fast. Baton does not change your clone.

### Open PR links in Baton

Baton uses links of the form `baton://pr/<number>`. You can make PR links from Amp or Slack open in Baton. Add this rewrite to your [Finicky](https://github.com/johnste/finicky) config. Change `owner/name` to your repo:

```js
const REPO = "owner/name";
const OPEN_PRS_IN_BATON = ["com.ampcode.amp.macos", "com.tinyspeck.slackmacgap"];

const prNumber = (url) => {
  const m =
    (url.host.endsWith("github.com") && url.pathname.match(new RegExp(`^/${REPO}/pull/(\\d+)`, "i"))) ||
    (url.host.startsWith("app.graphite") && url.pathname.match(new RegExp(`^/github/pr/${REPO}/(\\d+)`, "i")));
  return m ? m[1] : null;
};

export default {
  defaultBrowser: "Safari",
  rewrite: [{
    // Hold Shift while you click to open the PR in the browser.
    match: (url, { opener }) =>
      OPEN_PRS_IN_BATON.includes(opener?.bundleId ?? "") && !finicky.getModifierKeys().shift && prNumber(url) !== null,
    url: (url) => `baton://pr/${prNumber(url)}`,
  }],
};
```

## How Baton works

```mermaid
flowchart LR
  GH[GitHub GraphQL and gh] --> Core
  Amp[Amp and Claude Code threads] --> Core
  Core[baton-core<br/>sync, ball, briefs, SQLite] --> App[baton-app<br/>Rune UI]
  Core --> CLI[baton CLI<br/>for you and your agents]
```

- **`core`** gets all tracked PRs with one GitHub query every five minutes. It gets the PR branches into a local git mirror and prepares the diffs. It finds who has the ball and writes the briefs. It keeps all data in SQLite.
- **`app`** is the Mac app. It uses [Rune](https://github.com/anomalyco/rune), a GPU UI framework from the OpenCode team. The Rune diff view shows large diffs, split and unified modes, word changes and notes below lines.
- **`cli`** is the `baton` command.

### Develop

```sh
cargo build -p baton-app -p baton-cli
cargo test -p baton-core -p baton-app
./target/debug/baton-app                       # run the app
./target/debug/baton-app --list-scenes         # list the named states for screenshots
BATON_DEMO=1 ./target/debug/baton-app --snap out.png --scene pr-note --size 1440x900 --settle
python3 scripts/demo-data.py                   # rebuild the demo data
```

The Rune headless renderer made the images in this README from the demo data. `--snap` makes the stills. `--video` with a `--script` of key and wheel events makes the clips.
