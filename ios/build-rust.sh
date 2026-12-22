#!/bin/sh
# Xcode build phase: builds phone/ as a static library for the platform Xcode is building
# for, and puts it where the Baton target links it from.
set -eu
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"

case "${PLATFORM_NAME:-iphoneos}" in
  iphonesimulator) TRIPLE=aarch64-apple-ios-sim ;;
  *) TRIPLE=aarch64-apple-ios ;;
esac
case "${CONFIGURATION:-Debug}" in
  Release) PROFILE=release; FLAG=--release ;;
  *) PROFILE=debug; FLAG= ;;
esac

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
OUT="${DERIVED_FILE_DIR:-$ROOT/ios/build}/rust"

# Xcode sets SDK variables for C compilers that confuse build scripts for other targets.
unset SDKROOT LIBRARY_PATH
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-17.0}"

rustup target add "$TRIPLE" >/dev/null 2>&1 || true
cargo build --manifest-path "$ROOT/Cargo.toml" -p baton-phone --lib --target "$TRIPLE" $FLAG
mkdir -p "$OUT"
cp "$TARGET_DIR/$TRIPLE/$PROFILE/libbaton_phone.a" "$OUT/libbaton_phone.a"
