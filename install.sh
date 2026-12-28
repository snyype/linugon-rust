#!/bin/sh
# Linugon installer: curl -fsSL URL | sh
set -eu

REPO="${LINUGON_REPO:-snyype/linugon-rust}"
ROOT="${LINUGON_HOME:-$HOME/linugon}"

say() { printf '%s\n' "$*"; }
die() { say "error: $*" >&2; exit 1; }

main() {
    [ "$(uname -s)" = Linux ] || die "Linugon runs on Linux only"
    [ "$(id -u)" != 0 ] || die "run this as your normal user, without sudo"
    for c in curl tar gzip sha256sum; do
        command -v "$c" >/dev/null 2>&1 || die "$c is required"
    done
    case "$(uname -m)" in
        x86_64 | amd64) arch=x86_64 ;;
        aarch64 | arm64) arch=aarch64 ;;
        *) die "unsupported CPU: $(uname -m)" ;;
    esac

    if [ -n "${LINUGON_VERSION:-}" ]; then
        base="https://github.com/$REPO/releases/download/v${LINUGON_VERSION#v}"
    else
        base="https://github.com/$REPO/releases/latest/download"
    fi
    base="${LINUGON_DOWNLOAD:-$base}"
    file="linugon-$arch-linux.tar.gz"
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT

    say "Downloading Linugon ($arch)..."
    curl -fsSL --retry 3 -o "$tmp/$file" "$base/$file" || die "download failed: $base/$file"
    curl -fsSL --retry 3 -o "$tmp/SHA256SUMS" "$base/SHA256SUMS" || die "checksum download failed"
    (cd "$tmp" && grep "  $file\$" SHA256SUMS | sha256sum -c - >/dev/null 2>&1) || die "checksum mismatch"

    mkdir -p "$ROOT/bin"
    tar -xzf "$tmp/$file" -C "$tmp"
    mv -f "$tmp/linugon" "$ROOT/bin/linugon"

    # Piped scripts must borrow the terminal.
    if [ -t 0 ]; then
        "$ROOT/bin/linugon" install "$@"
    elif (: </dev/tty) 2>/dev/null; then
        "$ROOT/bin/linugon" install "$@" </dev/tty
    else
        "$ROOT/bin/linugon" install --yes "$@"
    fi
}

main "$@"
