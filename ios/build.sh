#!/usr/bin/env bash
# OpenFayth iOS 27 (ARM64, Apple Metal, no JIT) build, sign, install and ISO copy script.
#
# Usage:
#   ./ios/build.sh [--build] [--sign] [--install] [--copy-iso [path/to/game.iso]] [--all] [--skip-rust]
#
# Defaults to --build when called with no arguments.
# Reads optional signing/device configuration from ios/local.env (see ios/local.env.example).

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
IOS_DIR="$ROOT/ios"
BUILD_DIR="$ROOT/build/ios"
APP_DIR="$BUILD_DIR/OpenFayth.app"
APP_BIN="$APP_DIR/OpenFayth"
SDL_DIR="$ROOT/third_party/sdl2-ios"
LIBMAIN="$ROOT/game/target/aarch64-apple-ios/release/libmain.a"
LIBGAMECODE="$ROOT/game/generated/target/aarch64-apple-ios/release/libgame_code.a"

if [ -f "$IOS_DIR/local.env" ]; then
    # shellcheck disable=SC1091
    source "$IOS_DIR/local.env"
fi

export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"
BUNDLE_ID="${BUNDLE_ID:-com.openfayth.ios}"
SIGN_IDENTITY="${SIGN_IDENTITY:-}"
PROVISIONING_PROFILE="${PROVISIONING_PROFILE:-}"
DEVICE_ID="${DEVICE_ID:-}"
ISO_PATH="${ISO_PATH:-}"
CARGO_JOBS="${CARGO_JOBS:-2}"

DO_BUILD=0
DO_SIGN=0
DO_INSTALL=0
DO_COPY_ISO=0
SKIP_RUST=0

if [ $# -eq 0 ]; then
    DO_BUILD=1
fi

while [ $# -gt 0 ]; do
    case "$1" in
        --build) DO_BUILD=1 ;;
        --sign) DO_SIGN=1 ;;
        --install) DO_INSTALL=1 ;;
        --copy-iso)
            DO_COPY_ISO=1
            if [ $# -ge 2 ] && [[ "$2" != --* ]]; then
                ISO_PATH="$2"
                shift
            fi
            ;;
        --all)
            DO_BUILD=1
            DO_SIGN=1
            DO_INSTALL=1
            [ -n "$ISO_PATH" ] && DO_COPY_ISO=1
            ;;
        --skip-rust) SKIP_RUST=1 ;;
        -h|--help)
            sed -n '2,12p' "$0"
            exit 0
            ;;
        *)
            echo "Unknown option: $1" >&2
            exit 1
            ;;
    esac
    shift
done

fail() { echo "ios/build.sh: $*" >&2; exit 1; }

resolve_device() {
    if [ -n "$DEVICE_ID" ]; then
        return 0
    fi
    DEVICE_ID="$(xcrun devicectl list devices 2>/dev/null | awk '/connected|available/ && /iPhone|iPad/ { for (i=1; i<=NF; i++) if ($i ~ /^[0-9A-Fa-f-]{20,}$/) { print $i; exit } }')"
    [ -n "$DEVICE_ID" ] || fail "No connected iOS device found. Plug your iPhone via USB-C or set DEVICE_ID in ios/local.env."
}

if [ "$DO_BUILD" -eq 1 ]; then
    [ -f "$SDL_DIR/lib/libSDL2.a" ] || fail "Missing $SDL_DIR/lib/libSDL2.a (build static SDL2 for iOS arm64 first)."
    [ -d "$ROOT/game/generated" ] || fail "Missing game/generated/. Run tools/generate.py with your own PAL FFX ISO first."

    if [ "$SKIP_RUST" -eq 0 ]; then
        echo "==> Building libmain.a for aarch64-apple-ios (release, -j $CARGO_JOBS)..."
        cargo build \
            --manifest-path "$ROOT/game/Cargo.toml" \
            -p ffx-play \
            --lib \
            --profile release \
            --target aarch64-apple-ios \
            -j "$CARGO_JOBS"
        echo "==> Building libgame_code.a for aarch64-apple-ios (release, -j $CARGO_JOBS)..."
        cargo rustc \
            --manifest-path "$ROOT/game/generated/Cargo.toml" \
            -p game-code \
            --lib \
            --crate-type staticlib \
            --profile release \
            --target aarch64-apple-ios \
            -j "$CARGO_JOBS"
    fi
    [ -f "$LIBMAIN" ] || fail "Missing $LIBMAIN"
    [ -f "$LIBGAMECODE" ] || fail "Missing $LIBGAMECODE"

    SDK_PATH="$(xcrun --sdk iphoneos --show-sdk-path)"
    mkdir -p "$APP_DIR"

    echo "==> Compiling ios/main.m (arm64, iphoneos SDK: $SDK_PATH)..."
    xcrun --sdk iphoneos clang \
        -arch arm64 \
        -isysroot "$SDK_PATH" \
        -miphoneos-version-min=16.0 \
        -fobjc-arc \
        -O2 \
        -Wall -Wextra \
        -I"$SDL_DIR/include/SDL2" \
        -c "$IOS_DIR/main.m" \
        -o "$BUILD_DIR/main.o"

    echo "==> Linking $APP_BIN..."
    xcrun --sdk iphoneos clang \
        -arch arm64 \
        -isysroot "$SDK_PATH" \
        -miphoneos-version-min=16.0 \
        -fobjc-arc \
        -dead_strip \
        "$BUILD_DIR/main.o" \
        "$LIBMAIN" \
        "$LIBGAMECODE" \
        "$SDL_DIR/lib/libSDL2.a" \
        -lc++ -lz -liconv -lm -lpthread \
        -framework AVFoundation \
        -framework AudioToolbox \
        -framework CoreAudio \
        -framework CoreBluetooth \
        -framework CoreFoundation \
        -framework CoreGraphics \
        -framework CoreMotion \
        -framework CoreVideo \
        -framework Foundation \
        -framework Metal \
        -framework OpenGLES \
        -framework QuartzCore \
        -framework Security \
        -framework UIKit \
        -weak_framework CoreHaptics \
        -weak_framework GameController \
        -o "$APP_BIN"

    echo "==> Packaging Info.plist and licence notice..."
    cp "$IOS_DIR/Info.plist" "$APP_DIR/Info.plist"
    /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier $BUNDLE_ID" "$APP_DIR/Info.plist"
    printf 'APPL????' > "$APP_DIR/PkgInfo"

    ICON_SRC=""
    if [ -f "$IOS_DIR/AppIcon.local.png" ]; then
        ICON_SRC="$IOS_DIR/AppIcon.local.png"
    elif [ -f "$IOS_DIR/AppIcon.png" ]; then
        ICON_SRC="$IOS_DIR/AppIcon.png"
    fi
    if [ -n "$ICON_SRC" ]; then
        echo "==> Compiling iOS AppIcon from $(basename "$ICON_SRC")..."
        ICONSET="$BUILD_DIR/Assets.xcassets/AppIcon.appiconset"
        rm -rf "$BUILD_DIR/Assets.xcassets"
        mkdir -p "$ICONSET"
        # Flatten alpha and ensure exact 1024x1024 PNG for actool.
        sips -s format png -z 1024 1024 "$ICON_SRC" --out "$ICONSET/AppIcon-1024.png" >/dev/null
        cat > "$BUILD_DIR/Assets.xcassets/Contents.json" <<'EOF'
{
  "info" : {
    "author" : "xcode",
    "version" : 1
  }
}
EOF
        cat > "$ICONSET/Contents.json" <<'EOF'
{
  "images" : [
    {
      "filename" : "AppIcon-1024.png",
      "idiom" : "universal",
      "platform" : "ios",
      "size" : "1024x1024"
    }
  ],
  "info" : {
    "author" : "xcode",
    "version" : 1
  }
}
EOF
        PARTIAL_PLIST="$BUILD_DIR/assetcatalog_generated_info.plist"
        xcrun actool "$BUILD_DIR/Assets.xcassets" \
            --compile "$APP_DIR" \
            --platform iphoneos \
            --minimum-deployment-target 16.0 \
            --app-icon AppIcon \
            --output-partial-info-plist "$PARTIAL_PLIST" >/dev/null
        python3 - "$APP_DIR/Info.plist" "$PARTIAL_PLIST" <<'PYEOF'
import plistlib, sys
info_path, partial_path = sys.argv[1], sys.argv[2]
with open(info_path, "rb") as f:
    info = plistlib.load(f)
with open(partial_path, "rb") as f:
    partial = plistlib.load(f)
info.update(partial)
with open(info_path, "wb") as f:
    plistlib.dump(info, f)
PYEOF
    fi

    {
        echo "OpenFayth for iOS (GPL-3.0-or-later)"
        echo "Original project by mugigi and contributors."
        echo "No Final Fantasy X game assets are included; supply your own PAL ISO."
        echo ""
        cat "$ROOT/CREDITS.md"
        echo ""
        cat "$ROOT/LICENSE"
    } > "$APP_DIR/NOTICE.txt"

    echo "==> Verifying binary architecture and linked libraries..."
    lipo -info "$APP_BIN"
    otool -L "$APP_BIN"
    NON_SYS="$(otool -L "$APP_BIN" | tail -n +2 | awk '{print $1}' | grep -Ev '^(/System/Library/|/usr/lib/)' || true)"
    if [ -n "$NON_SYS" ]; then
        fail "Unexpected non-system dynamic libraries linked:\n$NON_SYS"
    fi
    echo "==> Built unsigned bundle: $APP_DIR (arm64, Apple system frameworks only)"
fi

if [ "$DO_SIGN" -eq 1 ]; then
    [ -d "$APP_DIR" ] || fail "Missing $APP_DIR. Run with --build first."
    [ -n "$SIGN_IDENTITY" ] || fail "SIGN_IDENTITY is empty. Set it in ios/local.env (check: security find-identity -v -p codesigning)."
    [ -n "$PROVISIONING_PROFILE" ] && [ -f "$PROVISIONING_PROFILE" ] || fail "PROVISIONING_PROFILE missing or not found. Set it in ios/local.env."

    echo "==> Embedding provisioning profile and extracting entitlements..."
    cp "$PROVISIONING_PROFILE" "$APP_DIR/embedded.mobileprovision"
    PROFILE_PLIST="$BUILD_DIR/profile.plist"
    ENTITLEMENTS="$BUILD_DIR/entitlements.plist"
    security cms -D -i "$PROVISIONING_PROFILE" > "$PROFILE_PLIST"
    /usr/libexec/PlistBuddy -x -c "Print :Entitlements" "$PROFILE_PLIST" > "$ENTITLEMENTS"

    # Match CFBundleIdentifier to the provisioning profile's application-identifier when explicit.
    APP_ID="$(/usr/libexec/PlistBuddy -c "Print :application-identifier" "$ENTITLEMENTS" 2>/dev/null || true)"
    if [ -n "$APP_ID" ] && [[ "$APP_ID" != *'*'* ]]; then
        PROFILE_BID="${APP_ID#*.}"
        if [ -n "$PROFILE_BID" ]; then
            BUNDLE_ID="$PROFILE_BID"
            /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier $BUNDLE_ID" "$APP_DIR/Info.plist"
        fi
    fi

    echo "==> Signing $APP_DIR with '$SIGN_IDENTITY' (bundle id: $BUNDLE_ID)..."
    codesign --force --sign "$SIGN_IDENTITY" --entitlements "$ENTITLEMENTS" --timestamp=none "$APP_DIR"
    codesign --verify --deep --strict --verbose=2 "$APP_DIR"
    echo "==> Signed OK: $APP_DIR"
fi

if [ "$DO_INSTALL" -eq 1 ]; then
    [ -d "$APP_DIR" ] || fail "Missing $APP_DIR. Run with --build --sign first."
    resolve_device
    echo "==> Installing $APP_DIR on device $DEVICE_ID..."
    xcrun devicectl device install app --device "$DEVICE_ID" "$APP_DIR"
    echo "==> Installed OK (bundle id: $BUNDLE_ID)"
fi

if [ "$DO_COPY_ISO" -eq 1 ]; then
    [ -n "$ISO_PATH" ] && [ -f "$ISO_PATH" ] || fail "ISO_PATH missing or not found. Pass --copy-iso /path/to/game.iso or set ISO_PATH in ios/local.env."
    resolve_device
    echo "==> Copying $(basename "$ISO_PATH") to Documents/game.iso on device $DEVICE_ID ($BUNDLE_ID)..."
    xcrun devicectl device copy to \
        --device "$DEVICE_ID" \
        --domain-type appDataContainer \
        --domain-identifier "$BUNDLE_ID" \
        --source "$ISO_PATH" \
        --destination Documents/game.iso
    echo "==> Copied Documents/game.iso OK"
fi
