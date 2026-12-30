#!/usr/bin/env bash
# Builds dist/Mecanotes.ipa for iOS 15 and up, or with "sim" dist/Mecanotes.app for the simulator. Needs a Mac with Xcode.
# The .ipa only has an ad-hoc signature: for jailbroken phones, TrollStore, or tools that sign it themselves.
set -euo pipefail
cd "$(dirname "$0")/.."
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build" IPHONEOS_DEPLOYMENT_TARGET=15.0
target=aarch64-apple-ios; [ "${1:-}" = sim ] && target=aarch64-apple-ios-sim
cargo build --release --bin mecanotes --target "$target"
ver="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
rm -rf target/ios; app=target/ios/Payload/Mecanotes.app; mkdir -p "$app" dist
cp "target/$target/release/mecanotes" ios/*.png "$app/"
sed "s/VERSION/$ver/" ios/Info.plist > "$app/Info.plist"; plutil -lint "$app/Info.plist"; plutil -convert binary1 "$app/Info.plist"
printf 'APPL????' > "$app/PkgInfo"
codesign --force --sign - "$app"
if [ "${1:-}" = sim ]; then rm -rf dist/Mecanotes.app; cp -R "$app" dist/; exit; fi
xcrun vtool -show-build "$app/mecanotes" | grep -E "platform|minos"
xcrun vtool -show-build "$app/mecanotes" | grep -qE "minos 15\.0"
rm -f dist/Mecanotes.ipa; (cd target/ios && zip -qr ../../dist/Mecanotes.ipa Payload); ls -la dist
