#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if [[ "$(git rev-parse --abbrev-ref HEAD)" != local ]]; then
    echo "not on the local branch" >&2
    exit 1
fi
if ! git diff --quiet || ! git diff --cached --quiet; then
    echo "uncommitted changes; commit them first" >&2
    exit 1
fi

git fetch upstream --tags --prune --quiet
CURRENT="$(git describe --tags --abbrev=0 --match 'v[0-9]*' --exclude '*-beta*')"
TARGET="${1:-$(git tag --list 'v[0-9]*' | grep -v -- '-beta' | sort -V | tail -1)}"
git rev-parse --verify --quiet "$TARGET^{commit}" >/dev/null || {
    echo "unknown target: $TARGET" >&2
    exit 1
}

echo "based on: $CURRENT"
echo "target:   $TARGET"
if [[ "$(git rev-parse "$CURRENT^{commit}")" == "$(git rev-parse "$TARGET^{commit}")" ]]; then
    echo "already up to date"
    exit 0
fi
if ! git merge-base --is-ancestor "$CURRENT" "$TARGET"; then
    echo "$TARGET does not contain $CURRENT; pick a newer target" >&2
    exit 1
fi

BACKUP="backup/local-$(date +%Y%m%d-%H%M%S)-$CURRENT"
git tag "$BACKUP"
echo "backup:   $BACKUP"
echo "our commits:"
git log --oneline "$CURRENT..refs/heads/local" --

if ! git rebase --onto "$TARGET" "$CURRENT" local; then
    cat >&2 <<EOF

Conflicts. Resolve them, then: git add <files> && git rebase --continue
To give up and return to the state before syncing: git rebase --abort
(the backup tag $BACKUP also keeps it)
EOF
    exit 1
fi
echo "rebased onto $TARGET; now run the checks and local/build-install.sh"
