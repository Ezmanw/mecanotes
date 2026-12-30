#!/usr/bin/env bash
# Builds dist/Mecanotes.apk. Usage: tools/build_apk.sh [abi ...]   (default arm64-v8a)
# Needs cargo-ndk, the Android SDK, NDK 30 (Skia needs its libc++) and a JDK. KEYSTORE and KEYSTORE_PASS choose the signing key;
# without them a throwaway debug key is used.
set -euo pipefail
cd "$(dirname "$0")/.."
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build" # keeps your folder names out of the app
export ANDROID_HOME="${ANDROID_HOME:-$HOME/Android/Sdk}"
[ -n "${JAVA_HOME:-}" ] || { for j in "$HOME"/sdk/jdk/*; do [ -x "$j/bin/javac" ] && export JAVA_HOME="$j"; done; }
export PATH="$JAVA_HOME/bin:$PATH"
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$(ls -d "$ANDROID_HOME"/ndk/30.* | tail -1)}"
bt="$(ls -d "$ANDROID_HOME"/build-tools/3[56].* | tail -1)"
jar="$ANDROID_HOME/platforms/android-36/android.jar"
export ANDROID_JAR="$jar" ANDROID_BUILD_TOOLS_VERSION="$(basename "$bt")"
[ $# -gt 0 ] || set -- arm64-v8a
out=target/apk; rm -rf "$out"; mkdir -p "$out/lib" dist
targets=(); for a in "$@"; do targets+=(-t "$a"); done
cargo ndk "${targets[@]}" -P 26 -o "$out/lib" build --release --lib
nm="$(ls "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*/bin/llvm-nm)"
if "$nm" -D --undefined-only "$out"/lib/*/*.so | grep _ZNSt; then echo "C++ symbols are missing: the app would not start. Use a newer NDK." >&2; exit 1; fi
ver="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
IFS=. read -r a b c <<<"$ver"
"$bt/aapt2" compile --dir android/res -o "$out/res.zip"
"$bt/aapt2" link -o "$out/base.apk" -I "$jar" --manifest android/AndroidManifest.xml --min-sdk-version 26 --target-sdk-version 36 \
    --version-name "$ver" --version-code $((a * 10000 + b * 100 + c)) "$out/res.zip"
mkdir -p "$out/classes"
javac -nowarn -source 8 -target 8 -bootclasspath "$jar" -d "$out/classes" $(find android/java -name '*.java') 2>&1 | grep -v warning || true
"$bt/d8" --release --min-api 26 --lib "$jar" --output "$out" $(find "$out/classes" -name '*.class')
(cd "$out" && zip -q -r base.apk lib classes.dex)
"$bt/zipalign" -f -P 16 4 "$out/base.apk" "$out/aligned.apk"
if [ -z "${KEYSTORE:-}" ]; then
    KEYSTORE=target/debug.keystore KEYSTORE_PASS=android
    [ -f "$KEYSTORE" ] || keytool -genkeypair -keystore "$KEYSTORE" -storepass android -alias key -dname CN=debug -keyalg RSA -validity 10000
fi
export KEYSTORE_PASS
"$bt/apksigner" sign --ks "$KEYSTORE" --ks-pass env:KEYSTORE_PASS --out dist/Mecanotes.apk "$out/aligned.apk"
rm -f dist/Mecanotes.apk.idsig
ls -la dist/Mecanotes.apk
