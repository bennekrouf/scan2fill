#!/bin/bash
# Written by ShipScreen before each build — edits here are replaced.

# Exit on error
set -e

export ANDROID_HOME="$HOME/Library/Android/sdk"
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk"
NDK_VERSION=$(ls -1 "$ANDROID_NDK_HOME" 2>/dev/null | grep -E '^[0-9]+\.' | sort -V | tail -1)
export ANDROID_NDK_HOME="$ANDROID_NDK_HOME/$NDK_VERSION"

echo "=== Building Android APK ==="
echo "NDK: $NDK_VERSION"
# The project's own Dioxus CLI, if it keeps one in .tools, comes before PATH's.
if [ -x ".tools/bin/dx" ]; then
    export PATH="$PWD/.tools/bin:$PATH"
fi
if ! command -v dx &>/dev/null; then
    echo "❌ Dioxus CLI (dx) not found — install it with: cargo install dioxus-cli --locked"
    exit 1
fi
DX_VERSION=$(dx --version 2>/dev/null | awk '$1 == "dioxus" { print $2 }')
if [ -z "$DX_VERSION" ]; then
    echo "❌ The dx found ($(command -v dx)) is not the Dioxus CLI — install it with: cargo install dioxus-cli --locked"
    exit 1
fi
# dx refuses to bundle a project whose Dioxus library is a different version.
LIB_VERSION=$(awk '/^name = "dioxus"$/ { getline; gsub(/version = |"/, ""); print; exit }' Cargo.lock 2>/dev/null)
if [ -n "$LIB_VERSION" ] && [ "$DX_VERSION" != "$LIB_VERSION" ]; then
    echo "❌ dx is $DX_VERSION ($(command -v dx)) but this project uses dioxus $LIB_VERSION — they must match."
    echo "   Either move the project to dx's version:  cargo update -p dioxus --precise $DX_VERSION"
    echo "   or install the matching dx into it:       cargo install dioxus-cli --version $LIB_VERSION --locked --root .tools"
    exit 1
fi
echo "dx: $DX_VERSION ($(command -v dx))"
echo

if ! dx bundle --platform android --release; then
    echo "⚠️ dx bundle failed. This is expected due to duplicate icons."
    echo "Attempting to resolve duplicate resources..."
fi

echo "🎨 Fixing launcher icons..."
RES_DIR="target/dx/scan2fil/release/android/app/app/src/main/res"
SOURCE_ICONS="manual_assets/android_icons"
if ! ls -d "$SOURCE_ICONS"/mipmap-* >/dev/null 2>&1; then
    ICON_SRC=$(awk '/^\[/ { b = ($0 == "[bundle]") } b && /^icon *=/ { split($0, a, "\""); print a[2]; exit }' Dioxus.toml 2>/dev/null || true)
    if [ -z "$ICON_SRC" ] || [ ! -f "$ICON_SRC" ]; then
        ICON_SRC="assets/icon.png"
    fi
    if [ -f "$ICON_SRC" ]; then
        SOURCE_ICONS="$(mktemp -d)/android_icons"
        for d in mdpi:48 hdpi:72 xhdpi:96 xxhdpi:144 xxxhdpi:192; do
            mkdir -p "$SOURCE_ICONS/mipmap-${d%%:*}"
            sips -s format png -z "${d##*:}" "${d##*:}" "$ICON_SRC" --out "$SOURCE_ICONS/mipmap-${d%%:*}/ic_launcher.png" >/dev/null
            cp "$SOURCE_ICONS/mipmap-${d%%:*}/ic_launcher.png" "$SOURCE_ICONS/mipmap-${d%%:*}/ic_launcher_round.png"
        done
        echo "   Launcher icons made from $ICON_SRC"
    else
        SOURCE_ICONS=""
    fi
fi
if [ -d "$RES_DIR" ] && [ -n "$SOURCE_ICONS" ]; then
    find "$RES_DIR" -name "ic_launcher.webp" -delete
    find "$RES_DIR" -name "ic_launcher_round.webp" -delete
    # Adaptive icon XMLs override PNGs on Android 8+ and show the default robot icon
    rm -f "$RES_DIR/mipmap-anydpi-v26/ic_launcher.xml"
    rm -f "$RES_DIR/mipmap-anydpi-v26/ic_launcher_round.xml"
    cp -r "$SOURCE_ICONS/"mipmap-* "$RES_DIR/"
    echo "✅ Icons updated."
elif [ -z "$SOURCE_ICONS" ]; then
    echo "⚠️  No app icon found (set a logo in ShipScreen, or put a mipmap-* set in manual_assets/android_icons) — keeping dx's default icons."
else
    echo "⚠️  Warning: Resources directory not found."
fi

echo "Resuming build with Gradle..."
cd target/dx/scan2fil/release/android/app
./gradlew assembleRelease
cd -

echo
echo "✅ Build complete"
