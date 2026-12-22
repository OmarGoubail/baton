#!/bin/sh
# Installs the renew job as a LaunchAgent for this user, or removes it with --remove.
set -eu
IOS="$(cd "$(dirname "$0")/.." && pwd)"
DEST="$HOME/Library/LaunchAgents/dev.baton.renew.plist"
launchctl bootout "gui/$(id -u)" "$DEST" 2>/dev/null || true
if [ "${1:-}" = "--remove" ]; then
    rm -f "$DEST"
    echo "Removed the Baton renew job."
    exit 0
fi
mkdir -p "$HOME/Library/LaunchAgents" "$HOME/Library/Logs/Baton"
sed -e "s|BATON_IOS|$IOS|g" -e "s|HOME|$HOME|g" "$IOS/renew/dev.baton.renew.plist.template" >"$DEST"
plutil -lint "$DEST" >/dev/null
launchctl bootstrap "gui/$(id -u)" "$DEST"
echo "Loaded $DEST. It runs every 2 hours; log: ~/Library/Logs/Baton/install.log"
