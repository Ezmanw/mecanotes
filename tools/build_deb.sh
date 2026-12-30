#!/usr/bin/env bash
# Builds dist/mecanotes_VERSION_amd64.deb
set -euo pipefail
umask 022
cd "$(dirname "$0")/.."
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build" # keeps your folder names out of the app
cargo build --release --bin mecanotes
ver="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
d=target/deb; rm -rf "$d"; mkdir -p dist "$d"/{DEBIAN,usr/bin,usr/share/applications,usr/share/icons/hicolor/256x256/apps,usr/share/doc/mecanotes}
install -m755 target/release/mecanotes "$d/usr/bin/mecanotes"
install -m644 assets/icon.png "$d/usr/share/icons/hicolor/256x256/apps/mecanotes.png"
install -m644 CREDITS.md "$d/usr/share/doc/mecanotes/copyright"
cat > "$d/usr/share/applications/mecanotes.desktop" <<X
[Desktop Entry]
Type=Application
Name=Mecanotes
Comment=Notes, recordings and lists that click
Exec=mecanotes
Icon=mecanotes
Categories=Utility;Office;
StartupWMClass=mecanotes
X
glibc="$(objdump -T target/release/mecanotes | grep -oE 'GLIBC_[0-9.]+' | sort -Vu | tail -1 | cut -d_ -f2)"
cat > "$d/DEBIAN/control" <<X
Package: mecanotes
Version: $ver
Architecture: amd64
Maintainer: Ezmanw <123383528+Ezmanw@users.noreply.github.com>
Depends: libc6 (>= $glibc), libasound2t64 | libasound2, libfontconfig1, libxkbcommon0, libgl1
Section: utils
Priority: optional
Description: A notes app that clicks
 Notes, voice recordings and lists with springs, cogs and small mechanical clicks.
X
dpkg-deb --root-owner-group -b "$d" "dist/mecanotes_${ver}_amd64.deb"
