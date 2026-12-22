# Baton service

The Baton service gives Baton's data and actions to the iPhone app and to other clients. It runs on one machine that is always on. Only that machine holds the GitHub and Amp credentials. Each client holds one device token.

```
iPhone (or another device) --HTTPS on your tailnet, device token--> tailscale serve --> baton (container) --gh, git--> GitHub
                                                                                          |
                                                                  prompt + mirror name, over the compose network (no published port)
                                                                                          v
                                                                              briefer (container) --amp--> Amp
```

Two containers run. `baton` holds the GitHub token and the device tokens, reads GitHub and sends the reviews you confirm. `briefer` runs the brief agents. It gets only the Amp key and a read-only copy of the git mirror, because a brief agent runs shell commands in a PR's code, and that code can try to make the agent leak secrets.

## Security

- The service listens on `127.0.0.1` only. `tailscale serve` puts HTTPS in front of it on your tailnet.
- Do not use Tailscale Funnel. Do not publish a public port.
- Every request except `/v1/health` needs a device token. Each device has its own token, so you can revoke one device.
- `BATON_ALLOW_LOGINS` can also require a Tailscale login. The service does not trust the login header alone.
- A review is sent only when the client says that you confirmed it. The client must also say which commit you read (`head_sha`). The service reads the PR from GitHub again first. It refuses the review when the PR has new commits (409) and when it cannot read GitHub (502). It writes each review to `writes.log`.
- Each container runs as a user that is not root. It has a read-only root file system and no Linux capabilities. `/tmp` is a small tmpfs. State is in the `baton-data` volume, which only `baton` mounts.
- The briefer refuses to start when it sees `GH_TOKEN`, `GITHUB_TOKEN`, `BATON_GITHUB_REPO` or a `devices.json`. It has no published port, mounts the mirror read-only, and runs one agent at a time. It can read the Amp key, because `amp` needs it.

## Deploy

1. Clone the repo on the host, and go to the repo root.
2. Make the settings files: `cp serve/baton.env.example serve/baton.env && cp serve/amp.env.example serve/amp.env && chmod 600 serve/*.env`.
3. Fill in `GH_TOKEN`, `BATON_GITHUB_REPO` and `BATON_URL` in `serve/baton.env`, and `AMP_API_KEY` in `serve/amp.env`. Do not put the Amp key in `baton.env` or the GitHub token in `amp.env`.
4. Build and start: `docker compose -f serve/compose.yaml up -d --build`.
5. Put it on your tailnet: `sudo tailscale serve --bg --https=8448 http://127.0.0.1:7878`.
6. Make sure that Funnel is off for this port: `tailscale funnel status` must not show 8448.
7. Add a device: `docker compose -f serve/compose.yaml exec baton baton-serve device add iphone`.
8. Open the pairing link on the device, or show it as a QR code: `qrencode -t ansiutf8 '<link>'`.

The first sync takes one to two minutes. Then the service syncs every five minutes, and asks the briefer for briefs for PRs that do not have one, one at a time.

To check the isolation, run `serve/test-briefer.sh` from the repo root while the containers run. Each line must say PASS. `serve/test-briefer.sh --agent` also gives a real brief agent a hostile prompt, which costs one Amp run. To write one PR's brief now, run `docker compose -f serve/compose.yaml exec baton baton-serve brief <n>`.

Set `BATON_PORT` in the shell before step 4 to use a port other than 7878.

## Settings

The service keeps its own Baton database in the volume. Use the `baton` CLI in the container to change settings, the same as on a Mac:

```
docker compose -f serve/compose.yaml exec baton baton set sections '<JSON from `baton set sections` on your Mac>'
docker compose -f serve/compose.yaml exec baton baton set review_rules 'Read `git show main:docs/review.md` and apply it.'
docker compose -f serve/compose.yaml exec baton baton set brief_model anthropic/claude-haiku-5-5
```

Briefs use `amp` by default. `claude` is not in the image.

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

Pull the repo, and run step 4 again. The Amp CLI in the image updates only when you build the image again.

## Run it without Docker

`cargo build --release -p baton-serve`, then run `target/release/baton-serve` with the same variables as in `baton.env`. Without `BATON_BRIEFER_URL` there are no briefs. `BATON_DEMO=1` serves the made-up demo data with no GitHub or Amp.
