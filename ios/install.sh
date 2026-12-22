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
[ -f "$IOS/install.env" ] && . "$IOS/install.env"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"

log() { echo "$(date '+%Y-%m-%d %H:%M:%S') $*" | tee -a "$LOG"; }
notify() {
    osascript -e "display notification \"$2\" with title \"$1\" sound name \"Funk\"" >/dev/null 2>&1 || true
}

# Seconds until the installed build expires, from the expiry this script last recorded.
left() {
    [ -s "$EXPIRY_FILE" ] || { echo 0; return; }
    echo $(( $(cat "$EXPIRY_FILE") - $(date +%s) ))
}

warn_if_close() {
    l=$(left)
    if [ "$l" -le $((WARN_DAYS * 86400)) ]; then
        if [ "$l" -le 0 ]; then msg="Baton on your iPhone has expired."; else msg="Baton on your iPhone stops opening in $((l / 3600)) h."; fi
        notify "Baton needs renewing" "$msg Keep the phone unlocked on this Mac's network, or run ios/install.sh --force. Log: $LOG"
    fi
}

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
        -allowProvisioningUpdates build >>"$LOG" 2>&1
}

# The expiry date in the profile Xcode embedded, in seconds since 1970.
built_expiry() {
    security cms -D -i "$APP/embedded.mobileprovision" 2>/dev/null >"$STATE/profile.plist" || return 1
    d=$(plutil -extract ExpirationDate raw -o - "$STATE/profile.plist") || return 1
    date -j -u -f '%Y-%m-%dT%H:%M:%SZ' "$d" +%s
}

log "Building Baton for $DEVICE (installed build has $(( $(left) / 3600 )) h left)."
if ! build; then
    log "Build failed. See the xcodebuild output above."
    notify "Baton build failed" "See $LOG"
    warn_if_close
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
