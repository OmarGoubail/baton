#!/usr/bin/env bash
# Builds Baton.app from the release binaries and installs it in ~/Applications.
# A Finder launch has no shell PATH, so the launcher sets the PATH gh and amp need.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release -p baton-cli -p baton-app
app="$HOME/Applications/Baton.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
# The icon: every size macOS asks for, from assets/icon.png.
set_dir="$(mktemp -d)/Baton.iconset"
mkdir -p "$set_dir"
for z in 16 32 128 256 512; do
  sips -z $z $z assets/icon.png --out "$set_dir/icon_${z}x${z}.png" >/dev/null
  sips -z $((z * 2)) $((z * 2)) assets/icon.png --out "$set_dir/icon_${z}x${z}@2x.png" >/dev/null
done
iconutil -c icns "$set_dir" -o "$app/Contents/Resources/Baton.icns"
cp target/release/baton-app "$app/Contents/MacOS/baton-app"
cat > "$app/Contents/MacOS/Baton" <<'EOF'
#!/bin/bash
export PATH="$HOME/.local/bin:$HOME/.amp/bin:$HOME/.volta/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
[ -f "$HOME/.config/baton/env" ] && . "$HOME/.config/baton/env"
exec "$(dirname "$0")/baton-app" "$@"
EOF
chmod +x "$app/Contents/MacOS/Baton"
cat > "$app/Contents/Info.plist" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Baton</string>
  <key>CFBundleIdentifier</key><string>dev.omargoubail.baton</string>
  <key>CFBundleExecutable</key><string>Baton</string>
  <key>CFBundleIconFile</key><string>Baton</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>CFBundleURLTypes</key><array><dict>
    <key>CFBundleURLName</key><string>dev.omargoubail.baton</string>
    <key>CFBundleURLSchemes</key><array><string>baton</string></array>
  </dict></array>
</dict></plist>
EOF
mkdir -p "$HOME/.local/bin"
cp target/release/baton "$HOME/.local/bin/baton"
codesign --force --sign - "$app" >/dev/null 2>&1 || true
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app" >/dev/null 2>&1 || true
echo "Installed $app and ~/.local/bin/baton"
