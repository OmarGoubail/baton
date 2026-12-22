# Baton service

The Baton service gives Baton's data and actions to the iPhone app and to other clients. It runs on one machine that is always on. Only that machine holds the GitHub and Amp credentials. Each client holds one device token.

```
iPhone (or another device) --HTTPS on your tailnet, device token--> tailscale serve --> baton (container) --gh, git--> GitHub
                                                                                          |
                                                                  prompt + mirror name, over the compose network (no published port)
                                                                                          v
                                                                     briefer (container) --model key only--> model API
```

Two containers run. `baton` holds the GitHub token, the Amp sign-in and the device tokens. It reads GitHub, links Amp threads and sends the reviews you confirm. `briefer` writes the AI briefs. It holds only a model API key and a read-only copy of the git mirror.

Briefs read PR text that anyone can write, and that text can try to steer the model. So the brief model is not an agent. It has no shell, no Amp and no credential. The briefer's own code calls the model API and gives the model four read-only git tools: diff, show, grep and log. The code checks each tool call and runs git with an empty environment and no external programs. The worst a hostile PR can do is change what its own brief says.

## Security

- The service listens on `127.0.0.1` only. `tailscale serve` puts HTTPS in front of it on your tailnet.
- Do not use Tailscale Funnel. Do not publish a public port.
- Every request except `/v1/health` needs a device token. Each device has its own token, so you can revoke one device.
- `BATON_ALLOW_LOGINS` can also require a Tailscale login. The service does not trust the login header alone.
- A review is sent only when the client says that you confirmed it. The client must also say which commit you read (`head_sha`). The service reads the PR from GitHub again first. It refuses the review when the PR has new commits (409) and when it cannot read GitHub (502). It writes each review to `writes.log`.
- Each container runs as a user that is not root. It has a read-only root file system and no Linux capabilities. `/tmp` is a small tmpfs. State is in the `baton-data` volume, which only `baton` mounts.
- The briefer refuses to start when it sees `GH_TOKEN`, `GITHUB_TOKEN`, `BATON_GITHUB_REPO`, `AMP_API_KEY` or a `devices.json`. It has no published port, mounts the mirror read-only, and writes one brief at a time. Its model key never reaches the model or a git command.
- The Amp sign-in has full access to your threads, so only the `baton` container has it. Never give it to the briefer.

## Deploy

1. Clone the repo on the host, and go to the repo root.
2. Make the settings files: `cp serve/baton.env.example serve/baton.env && cp serve/briefer.env.example serve/briefer.env && chmod 600 serve/*.env`.
3. In `serve/baton.env`, fill in `GH_TOKEN`, `BATON_GITHUB_REPO` and `BATON_URL`. The GitHub token is a classic token with the `repo` and `read:org` scopes; the sync reads your team slugs.
4. In `serve/briefer.env`, fill in `BRIEF_API_URL`, `BRIEF_API_KEY` and `BRIEF_MODEL`, an OpenAI-compatible API. Give the key a spending limit. To run without briefs, leave them empty and set `BATON_BRIEFS=0` in `baton.env`; the briefer then answers every request with 503.
5. Build and start: `docker compose -f serve/compose.yaml up -d --build`.
6. Sign in to Amp in the service: `docker compose -f serve/compose.yaml exec -it baton amp login`. The sign-in is kept in `/data/home`, on the `baton-data` volume, so it lasts across rebuilds. Thread links need it; the scoped Amp tokens cannot search threads.
7. Put it on your tailnet: `sudo tailscale serve --bg --https=8448 http://127.0.0.1:7878`.
8. Make sure that Funnel is off for this port: `tailscale funnel status` must not show 8448.
9. Add a device: `docker compose -f serve/compose.yaml exec baton baton-serve device add iphone`.
10. Open the pairing link on the device, or show it as a QR code: `qrencode -t ansiutf8 '<link>'`.

The first sync takes one to two minutes. Then the service syncs every five minutes, and asks the briefer for briefs for PRs that do not have one, one at a time.

To check the isolation, run `serve/test-briefer.sh` from the repo root while the containers run. Each line must say PASS. `serve/test-briefer.sh --agent` also gives the real model a hostile prompt, which costs one model call or a few. To write one PR's brief now, run `docker compose -f serve/compose.yaml exec baton baton-serve brief <n>`.

Set `BATON_PORT` in the shell before step 5 to use a port other than 7878.

## Settings

The service keeps its own Baton database in the volume. Use the `baton` CLI in the container to change settings, the same as on a Mac:

```
docker compose -f serve/compose.yaml exec baton baton set sections '<JSON from `baton set sections` on your Mac>'
docker compose -f serve/compose.yaml exec baton baton set review_rules 'Read `git show main:docs/review.md` and apply it.'
docker compose -f serve/compose.yaml exec baton baton set brief_provider off
```

The last line turns briefs off. The brief model is `BRIEF_MODEL` in `briefer.env`, not the Mac's brief setting.

## Devices

| Task | Command |
| --- | --- |
| Add a device, or give it a new token | `baton-serve device add <name>` |
| List devices | `baton-serve device list` |
| Revoke a device | `baton-serve device remove <name>` |

Run each command with `docker compose -f serve/compose.yaml exec baton` in front.

## API

All bodies are JSON. Every route except `/v1/health` needs `Authorization: Bearer <device token>`.

| Route | Result |
| --- | --- |
| `GET /v1/health` | `{ ok, version }` |
| `GET /v1/snapshot` | `{ repo, viewer, status, snapshot, briefs }`. `briefs` maps a PR number to `{ call, why }`. |
| `POST /v1/sync` | Asks for a sync now. Answers 202. |
| `GET /v1/pr/<n>` | `{ item, brief, diff, checks, comments, conversation }`. It also works for a PR that Baton does not track. |
| `POST /v1/pr/<n>/review` | `{ verdict, body, head_sha, confirmed: true }`. `verdict` is `approve`, `request_changes` or `comment`. |

## Update

Pull the repo, and run step 5 again. The Amp CLI in the image updates only when you build the image again.

## Run it without Docker

`cargo build --release -p baton-serve`, then run `target/release/baton-serve` with the same variables as in `baton.env`. Without `BATON_BRIEFER_URL` there are no briefs. `BATON_DEMO=1` serves the made-up demo data with no GitHub or Amp.
