# Baton for iPhone

The iPhone app reads your PRs and sends the reviews you confirm. It talks only to your Baton service (see `serve/`). The service holds the GitHub and Amp sign-in; the phone holds one device token, in the Keychain.

The app is the Rust crate in `phone/`, drawn by Rune. This folder is the Xcode wrapper: a C `main` that calls the crate, the Info.plist (the `baton://` link scheme), the icon, and scripts that install the app with a free Apple team and renew it.

```
phone/ (Rust + Rune) --cargo, from an Xcode build phase--> libbaton_phone.a --Xcode links and signs--> Baton.app --devicectl--> iPhone
```

## What you need

- A Mac with Xcode, signed in to your Apple ID (Xcode > Settings > Accounts). A free Personal Team works.
- Rust with `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`.
- Your iPhone in Developer Mode, paired with the Mac once over USB. After that, Wi-Fi is enough.
- A running Baton service on your tailnet, and Tailscale on the phone.

## First install

1. `cp ios/Local.xcconfig.example ios/Local.xcconfig`. Set your team ID and a bundle ID that is unique to you.
2. `cp ios/install.env.example ios/install.env`. Set `DEVICE` to the phone's identifier or name from `xcrun devicectl list devices`.
3. Run `ios/install.sh --force`. It builds a Release app, signs it with `-allowProvisioningUpdates`, and installs it.
4. On the phone, trust the developer once: Settings > General > VPN & Device Management.
5. On the service host, run `baton-serve device add iphone` (in the container, see `serve/README.md`). Open the `baton://pair` link it prints on the phone, or paste it into the app's address field.

## Renewal

A free team's build stops opening 7 days after Xcode makes its profile. `ios/renew/load.sh` loads a LaunchAgent that runs `install.sh` every 2 hours. The script does nothing while the installed build has more than 3 days left (`RENEW_DAYS`). Then it builds and installs a new one, up to 3 tries a minute apart. If the cached profile expires too soon, it deletes it so Xcode makes a new 7-day one.

You know that expiry is close in three ways:

- The app's inbox shows a yellow notice when fewer than 3 days are left.
- The Mac shows a notification when renewing fails with fewer than 2 days left (`WARN_DAYS`).
- `~/Library/Logs/Baton/install.log` has every run, and `~/Library/Application Support/Baton/install-expires` has the expiry time.

Renewal needs the Mac awake and logged in, and the phone unlocked once on the same network. `ios/renew/load.sh --remove` stops it.

When it fails, the notification says why:

| Notification | What to do |
| --- | --- |
| Sign in to Xcode | Xcode has no Apple ID ("No Accounts"). Open Xcode > Settings > Accounts, sign in, and run `ios/install.sh --force`. |
| Baton build failed | Read the end of `~/Library/Logs/Baton/install.log`. |
| Baton needs installing | The build worked but the phone was not reachable. Unlock it on the Mac's network, and run `ios/install.sh --force`. |

The script needs Xcode, not the Command Line Tools. When `xcode-select -p` points at the Command Line Tools, it uses `/Applications/Xcode.app`, or else the highest version of `/Applications/Xcode*.app`. To choose one, set `DEVELOPER_DIR` in `ios/install.env`.

## Develop

- Simulator: open `ios/Baton.xcodeproj` and run, or `xcodebuild -project ios/Baton.xcodeproj -scheme Baton -destination 'generic/platform=iOS Simulator' build`.
- Launch settings for screenshots: `BATON_URL`, `BATON_TOKEN`, `BATON_SCREEN` (`pr:1211`, `file:1176:0`, `review:1211`, `confirm:1211`, `pair`) and `BATON_DRAFT`. Pass them with `SIMCTL_CHILD_` in front to `xcrun simctl launch`. No launch setting sends anything.
- A service with demo data: start `BATON_DEMO=1 baton-serve`, then run `BATON_DEMO=1 baton-serve device add sim`. The demo clears its data each time it starts, so add the device after.
- After you change `project.yml`, run `xcodegen` in this folder and commit `Baton.xcodeproj`.
