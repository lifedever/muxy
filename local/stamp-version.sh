#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BASE="${1:-$(git describe --tags --abbrev=0 --match 'v[0-9]*.[0-9]*.[0-9]*' --exclude '*-beta*')}"
VERSION="${BASE#v}-local"

if ! git diff --quiet -- Cargo.toml Cargo.lock || ! git diff --cached --quiet -- Cargo.toml Cargo.lock; then
    echo "Cargo.toml or Cargo.lock has uncommitted changes" >&2
    exit 1
fi

python3 -I - "$ROOT" "$VERSION" <<'PY'
import pathlib
import re
import sys

root, version = pathlib.Path(sys.argv[1]), sys.argv[2]
manifest_path, lock_path = root / "Cargo.toml", root / "Cargo.lock"
manifest = manifest_path.read_text()
pattern = r'(\[workspace\.package\]\nversion = ")([^"\n]+)(")'
current = re.search(pattern, manifest)
if not current:
    sys.exit("workspace package version not found")
if current[2] == version:
    print(f"already {version}")
    sys.exit(0)
manifest = re.sub(pattern, lambda match: match[1] + version + match[3], manifest, count=1)
lock = lock_path.read_text()
for crate in sorted(root.glob("crates/*/Cargo.toml")):
    name = re.search(r'^name = "([^"]+)"$', crate.read_text(), re.MULTILINE)
    if not name:
        sys.exit(f"package name not found in {crate}")
    entry = r'(\[\[package\]\]\nname = "' + re.escape(name[1]) + r'"\nversion = ")' + re.escape(current[2]) + r'(")'
    lock, count = re.subn(entry, lambda match: match[1] + version + match[2], lock)
    if count != 1:
        sys.exit(f"{name[1]}: expected one Cargo.lock entry, found {count}")
manifest_path.write_text(manifest)
lock_path.write_text(lock)
print(f"{current[2]} -> {version}")
PY

if git diff --quiet -- Cargo.toml Cargo.lock; then
    exit 0
fi
git add Cargo.toml Cargo.lock
git commit -q -m "local: version $VERSION"
echo "committed: local: version $VERSION"
