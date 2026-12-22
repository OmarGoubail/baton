# Baton service

The Baton service gives Baton's data and actions to the iPhone app and to other clients. It runs on one machine that is always on. Only that machine holds the GitHub and Amp credentials. Each client holds one device token.

```
iPhone (or another device) --HTTPS on your tailnet, device token--> tailscale serve --> baton-serve in Docker --gh, git, amp--> GitHub, Amp
```

## Security

- The service listens on `127.0.0.1` only. `tailscale serve` puts HTTPS in front of it on your tailnet.
- Do not use Tailscale Funnel. Do not publish a public port.
- Every request except `/v1/health` needs a device token. Each device has its own token, so you can revoke one device.
- `BATON_ALLOW_LOGINS` can also require a Tailscale login. The service does not trust the login header alone.
- A review is sent only when the client says that you confirmed it. The service refuses a review when the PR has new commits since you read it. It writes each review to `writes.log`.
- The container runs as a user that is not root. It has a read-only root file system and no Linux capabilities. All state is in the `baton-data` volume.

## Deploy

1. Clone the repo on the host, and go to the repo root.
2. Make the settings file: `cp serve/baton.env.example serve/baton.env && chmod 600 serve/baton.env`.
3. Fill in `GH_TOKEN`, `AMP_API_KEY`, `BATON_GITHUB_REPO` and `BATON_URL` in `serve/baton.env`.
4. Build and start: `docker compose -f serve/compose.yaml up -d --build`.
5. Put it on your tailnet: `sudo tailscale serve --bg --https=8448 http://127.0.0.1:7878`.
6. Make sure that Funnel is off for this port: `tailscale funnel status` must not show 8448.
7. Add a device: `docker compose -f serve/compose.yaml exec baton baton-serve device add iphone`.
8. Open the pairing link on the device, or show it as a QR code: `qrencode -t ansiutf8 '<link>'`.

The first sync takes one to two minutes. Then the service syncs every five minutes, and writes briefs for PRs that do not have one, one at a time.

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

`cargo build --release -p baton-serve`, then run `target/release/baton-serve` with the same variables as in `baton.env`. `BATON_DEMO=1` serves the made-up demo data with no GitHub or Amp.
