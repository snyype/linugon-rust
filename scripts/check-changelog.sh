#!/bin/sh
# Every push needs a changelog entry.
cd "$(dirname "$0")/.." || exit 1
page=docs/changelog.html
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
grep -q "id=\"v$version\"" "$page" || { echo "$page has no entry for v$version"; exit 1; }
base=${1:-}
# New branches have no earlier commit.
if [ -n "$base" ] && git cat-file -e "$base^{commit}" 2>/dev/null; then
    git diff --name-only "$base" HEAD | grep -qx "$page" || { echo "this push does not update $page"; exit 1; }
fi
