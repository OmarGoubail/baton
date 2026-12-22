#!/bin/sh
# Builds Baton with your free (or paid) Apple team and installs it on your iPhone.
#
#   ios/install.sh           renew only when the installed build expires within RENEW_DAYS
#   ios/install.sh --force   build and install now
#
# A free Personal Team's profile lasts 7 days. Run this from launchd (see renew/) so the Mac
# installs a fresh build before the old one stops opening. Settings are in ios/install.env
# (git ignores it; copy install.env.example), and the team and bundle ID in Local.xcconfig.
set -u

IOS="$(cd "$(dirname "$0")" && pwd)"
STATE="$HOME/Library/Application Support/Baton"
LOG_DIR="$HOME/Library/Logs/Baton"
mkdir -p "$STATE" "$LOG_DIR"
LOG="$LOG_DIR/install.log"
EXPIRY_FILE="$STATE/install-expires"

DEVICE=""
RENEW_DAYS=3
WARN_DAYS=2
ATTEMPTS=3
DEVELOPER_DIR="${DEVELOPER_DIR:-}"
[ -f "$IOS/install.env" ] && . "$IOS/install.env"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"

log() { echo "$(date '+%Y-%m-%d %H:%M:%S') $*" | tee -a "$LOG"; }
notify() {
    log "Notified: $1. $2"
    osascript -e "display notification \"$2\" with title \"$1\" sound name \"Funk\"" >/dev/null 2>&1 || true
}

# Seconds until the installed build expires, from the expiry this script last recorded.
# 0 when this script has never installed Baton.
installed() { [ -s "$EXPIRY_FILE" ]; }
left() {
    installed || { echo 0; return; }
    echo $(( $(cat "$EXPIRY_FILE") - $(date +%s) ))
}

# Where Baton on the phone stands, for a notification.
standing() {
    l=$(left)
    if ! installed; then echo "Baton isn't on your iPhone yet."
    elif [ "$l" -le 0 ]; then echo "Baton on your iPhone has expired."
    else echo "Baton on your iPhone stops opening in $((l / 3600)) h."
    fi
}

# After a failed install: notify when it was a first install or expiry is close.
warn_if_close() {
    if ! installed || [ "$(left)" -le $((WARN_DAYS * 86400)) ]; then
        notify "Baton needs installing" "$(standing) Keep the phone unlocked on this Mac's network, then run ios/install.sh --force. Log: $LOG"
    fi
}

# xcodebuild needs Xcode, not the Command Line Tools that xcode-select often points at.
if [ -z "$DEVELOPER_DIR" ] && { xcode-select -p 2>/dev/null | grep -q CommandLineTools || ! xcrun --find xcodebuild >/dev/null 2>&1; }; then
    # /Applications/Xcode.app, else the highest version of /Applications/Xcode*.app.
    newest=$(for x in /Applications/Xcode*.app; do
        v=$(plutil -extract CFBundleShortVersionString raw -o - "$x/Contents/Info.plist" 2>/dev/null) && echo "$v $x"
    done | sort -V -r | head -1 | cut -d' ' -f2-)
    for x in /Applications/Xcode.app "$newest"; do
        if [ -x "$x/Contents/Developer/usr/bin/xcodebuild" ]; then DEVELOPER_DIR="$x/Contents/Developer"; break; fi
    done
    if [ -z "$DEVELOPER_DIR" ]; then
        log "Xcode isn't in /Applications. Install it, or set DEVELOPER_DIR in $IOS/install.env."
        notify "Baton can't build" "Xcode isn't installed. Install it, or set DEVELOPER_DIR in ios/install.env."
        exit 2
    fi
fi
[ -n "$DEVELOPER_DIR" ] && export DEVELOPER_DIR

if [ -z "$DEVICE" ]; then
    log "Set DEVICE in $IOS/install.env (see install.env.example)."
    notify "Baton install not set up" "Set DEVICE in ios/install.env."
    exit 2
fi

if [ "${1:-}" != "--force" ] && [ "$(left)" -gt $((RENEW_DAYS * 86400)) ]; then
    exit 0
fi

DERIVED="$STATE/DerivedData"
APP="$DERIVED/Build/Products/Release-iphoneos/Baton.app"

build() {
    xcodebuild -project "$IOS/Baton.xcodeproj" -scheme Baton -configuration Release \
        -destination 'generic/platform=iOS' -derivedDataPath "$DERIVED" \
        -allowProvisioningUpdates build >"$STATE/last-build.log" 2>&1
    rc=$?
    cat "$STATE/last-build.log" >>"$LOG"
    return $rc
}

# The expiry date in the profile Xcode embedded, in seconds since 1970.
built_expiry() {
    security cms -D -i "$APP/embedded.mobileprovision" 2>/dev/null >"$STATE/profile.plist" || return 1
    d=$(plutil -extract ExpirationDate raw -o - "$STATE/profile.plist") || return 1
    date -j -u -f '%Y-%m-%dT%H:%M:%SZ' "$d" +%s
}

if installed; then was="installed build has $(( $(left) / 3600 )) h left"; else was="not installed yet"; fi
log "Building Baton for $DEVICE with ${DEVELOPER_DIR:-$(xcode-select -p)} ($was)."
if ! build; then
    if grep -q "No Accounts" "$STATE/last-build.log"; then
        log "Xcode has no Apple ID signed in. Open Xcode > Settings > Accounts, sign in, then run ios/install.sh --force."
        notify "Sign in to Xcode" "Xcode on this Mac has no Apple ID, so it can't sign Baton. Open Xcode > Settings > Accounts and sign in. $(standing)"
    else
        log "Build failed. See the xcodebuild output above."
        notify "Baton build failed" "$(standing) See $LOG"
    fi
    exit 1
fi

new=$(built_expiry || echo 0)
# Xcode reuses a cached profile until it expires. If that leaves too little time, delete the
# cached profiles for this app so Xcode makes a new 7-day one, and build once more.
if [ "$new" -lt $(( $(date +%s) + RENEW_DAYS * 86400 )) ]; then
    team_app=$(plutil -extract Entitlements.application-identifier raw -o - "$STATE/profile.plist" 2>/dev/null)
    for dir in "$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles" "$HOME/Library/MobileDevice/Provisioning Profiles"; do
        for p in "$dir"/*.mobileprovision; do
            [ -f "$p" ] || continue
            if security cms -D -i "$p" 2>/dev/null | grep -q "<string>$team_app</string>"; then
                log "Removing cached profile $(basename "$p"), which expires too soon."
                rm -f "$p"
            fi
        done
    done
    build && new=$(built_expiry || echo 0)
fi

i=1
while [ "$i" -le "$ATTEMPTS" ]; do
    if xcrun devicectl device install app --device "$DEVICE" "$APP" >>"$LOG" 2>&1; then
        echo "$new" >"$EXPIRY_FILE"
        log "Installed. This build opens until $(date -r "$new" '+%a %d %b %H:%M')."
        exit 0
    fi
    log "Install attempt $i of $ATTEMPTS failed (phone locked, asleep or not reachable?)."
    i=$((i + 1))
    [ "$i" -le "$ATTEMPTS" ] && sleep 60
done

warn_if_close
exit 1
