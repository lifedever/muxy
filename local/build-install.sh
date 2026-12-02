#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_NAME="Muxy Beta"
BUNDLE_ID="com.muxy-beta.app"
INSTALL_DIR="${MUXY_LOCAL_INSTALL_DIR:-/Applications}"
DEST="$INSTALL_DIR/$APP_NAME.app"

case "$(uname -m)" in
    arm64) TARGET=aarch64-apple-darwin ;;
    x86_64) TARGET=x86_64-apple-darwin ;;
    *) echo "unsupported arch: $(uname -m)" >&2; exit 1 ;;
esac

for tool in cargo zig cmake xcrun; do
    command -v "$tool" >/dev/null || { echo "missing tool: $tool" >&2; exit 1; }
done
xcrun -f metal >/dev/null 2>&1 || {
    echo "missing Metal toolchain: xcodebuild -downloadComponent MetalToolchain" >&2
    exit 1
}

export MACOSX_DEPLOYMENT_TARGET=14.0
export LIBGHOSTTY_VT_SYS_OPTIMIZE=ReleaseFast
export CARGO_TARGET_DIR="$ROOT/target"
export CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO=packed
MUXY_ZIG="$(command -v zig)"
export MUXY_ZIG
export PATH="$ROOT/scripts/zig:$PATH"

cd "$ROOT"
echo "==> cargo build ($TARGET)"
cargo build --locked --release --target "$TARGET" -p muxy-app -p muxy-cli -p muxy-server
BIN="$CARGO_TARGET_DIR/$TARGET/release"

BASE_VERSION="$(git describe --tags --abbrev=0 --match 'v[0-9]*.[0-9]*.[0-9]*' --exclude '*-beta*' 2>/dev/null || echo v2.0.0)"
BASE_VERSION="${BASE_VERSION#v}"
COMMIT="$(git rev-parse --short HEAD)"

STAGE="$CARGO_TARGET_DIR/local-package"
rm -rf "$STAGE"
APP="$STAGE/$APP_NAME.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

echo "==> package $APP_NAME.app ($BASE_VERSION, $COMMIT)"
for binary in muxy-app muxy muxy-server; do
    install -m 755 "$BIN/$binary" "$APP/Contents/MacOS/$binary"
    strip -Sx "$APP/Contents/MacOS/$binary"
done

python3 -I - "$ROOT" "$APP/Contents/Info.plist" "$BASE_VERSION" "$COMMIT" <<'PY'
import pathlib
import plistlib
import re
import sys

root, plist, base, commit = sys.argv[1:5]
manifest = (pathlib.Path(root) / "Cargo.toml").read_text()
version = re.search(r'\[workspace\.package\]\nversion = "([^"\n]+)"', manifest)[1]
sys.path.insert(0, str(pathlib.Path(root) / "scripts"))
from release import bundle_info

info = bundle_info("2.0.0-beta.1", "1")
info.update(
    CFBundleShortVersionString=base,
    CFBundleVersion="0",
    MuxyVersion=version,
    CFBundleGetInfoString=f"Muxy Beta {base} local {commit}",
)
pathlib.Path(plist).write_bytes(plistlib.dumps(info))
PY
plutil -lint "$APP/Contents/Info.plist" >/dev/null
printf 'APPL????' > "$APP/Contents/PkgInfo"
cat LICENSE NOTICE crates/muxy-server/src/detection/THIRD_PARTY.md \
    crates/muxy-server/src/detection/LICENSE-herdr > "$APP/Contents/Resources/LICENSE"

ICON_SOURCE=local/AppIconLight.png
[[ -f "$ICON_SOURCE" ]] || ICON_SOURCE=packaging/macos/AppIconBeta.png
ICONSET="$STAGE/AppIcon.iconset"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$ICON_SOURCE" \
        --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    sips -z "$((size * 2))" "$((size * 2))" "$ICON_SOURCE" \
        --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil --convert icns --output "$APP/Contents/Resources/AppIcon.icns" "$ICONSET"

IDENTITY="-"
if security find-identity -v -p codesigning 2>/dev/null | grep -q '"Muxy Dev Local"'; then
    IDENTITY="Muxy Dev Local"
    echo "==> sign with $IDENTITY"
else
    echo "==> ad-hoc sign (run local/setup-signing.sh once so macOS keeps permissions across builds)"
fi
for binary in muxy muxy-server; do
    codesign --force --sign "$IDENTITY" "$APP/Contents/MacOS/$binary"
done
codesign --force --sign "$IDENTITY" --entitlements packaging/macos/Muxy.entitlements "$APP/Contents/MacOS/muxy-app"
codesign --force --sign "$IDENTITY" --entitlements packaging/macos/Muxy.entitlements "$APP"
codesign --verify --deep --strict "$APP"

if [[ "${1:-}" == "--no-install" ]]; then
    echo "built: $APP"
    exit 0
fi

app_running() {
    ps -axo args= | grep -Fx "$DEST/Contents/MacOS/muxy-app" >/dev/null
}

was_running=false
if app_running; then
    was_running=true
    echo "==> quit running $APP_NAME"
    osascript -e "tell application id \"$BUNDLE_ID\" to quit" >/dev/null 2>&1 || true
    for _ in $(seq 1 50); do
        app_running || break
        sleep 0.2
    done
    if app_running; then
        echo "$APP_NAME is still running; quit it and run again" >&2
        exit 1
    fi
fi

echo "==> install $DEST"
INCOMING="$INSTALL_DIR/.$APP_NAME.incoming.app"
OUTGOING="$INSTALL_DIR/.$APP_NAME.outgoing.app"
rm -rf "$INCOMING" "$OUTGOING"
ditto "$APP" "$INCOMING"
if [[ -e "$DEST" ]]; then
    mv "$DEST" "$OUTGOING"
fi
if ! mv "$INCOMING" "$DEST"; then
    [[ -e "$OUTGOING" ]] && mv "$OUTGOING" "$DEST"
    exit 1
fi

RETIRED="$HOME/Library/Application Support/Muxy Dev/retired-apps.noindex"
LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
runs_from() {
    [[ -n "$(lsof -n -a -d txt +D "$1" 2>/dev/null | awk 'NR > 1' || true)" ]]
}
if [[ -e "$OUTGOING" ]]; then
    mkdir -p "$RETIRED"
    if runs_from "$OUTGOING" && [[ "$(stat -f %d "$INSTALL_DIR")" == "$(stat -f %d "$RETIRED")" ]]; then
        kept="$RETIRED/$(date +%Y%m%d-%H%M%S)"
        mkdir -p "$kept"
        mv "$OUTGOING" "$kept/$APP_NAME.app"
        "$LSREGISTER" -u "$kept/$APP_NAME.app" >/dev/null 2>&1 || true
        echo "==> kept the previous build while the server still runs from it: $kept"
    else
        rm -rf "$OUTGOING"
    fi
fi
shopt -s nullglob
for kept in "$RETIRED"/*/; do
    runs_from "$kept" || rm -rf "$kept"
done
shopt -u nullglob

if $was_running; then
    clean_env=()
    while IFS= read -r name; do
        clean_env+=(-u "$name")
    done < <(env | sed -n 's/^\(CLAUDE[A-Z_]*\)=.*/\1/p')
    env ${clean_env[@]+"${clean_env[@]}"} open "$DEST"
fi
echo "installed: $DEST ($BASE_VERSION, $COMMIT)"
