#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

if [[ "$(git rev-parse --abbrev-ref HEAD)" != main ]]; then
    echo "not on the main branch" >&2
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

BACKUP="backup/main-$(date +%Y%m%d-%H%M%S)-$CURRENT"
git tag "$BACKUP"
echo "backup:   $BACKUP"
echo "our commits:"
git log --oneline "$CURRENT..refs/heads/main" --

DROP_VERSION="sed -i '' -e '/^pick [0-9a-f]* \(# \)\{0,1\}local: version /s/^pick/drop/'"
if ! GIT_SEQUENCE_EDITOR="$DROP_VERSION" git rebase -i --onto "$TARGET" "$CURRENT" main; then
    cat >&2 <<EOF

Conflicts. Resolve them, then: git add <files> && git rebase --continue
After the rebase finishes: local/stamp-version.sh $TARGET
To give up and return to the state before syncing: git rebase --abort
(the backup tag $BACKUP also keeps it)
EOF
    exit 1
fi
"$ROOT/local/stamp-version.sh" "$TARGET"
echo "rebased onto $TARGET; now run the checks and local/build-install.sh"
