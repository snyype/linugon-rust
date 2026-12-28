#!/bin/sh
# Comments: one line, seven words maximum.
cd "$(dirname "$0")/.." || exit 1
awk '
FNR == 1 { prev = 0 }
{
    line = $0; c = ""
    if (FILENAME ~ /\.rs$/) {
        if (match(line, /(^|[ \t])\/\/[\/!]?( |$)/)) c = substr(line, RSTART + RLENGTH)
        else if (line ~ /^[ \t]*\/\/[\/!]?$/) c = "-"
    } else if (FNR > 1 && match(line, /(^|[ \t])# /)) c = substr(line, RSTART + RLENGTH)
    whole = (line ~ /^[ \t]*(\/\/|#)/)
    if (c != "") {
        n = split(c, w, /[ \t]+/)
        if (n > 7) { print FILENAME ":" FNR ": " n " words: " c; bad = 1 }
        if (whole && prev) { print FILENAME ":" FNR ": comment spans lines"; bad = 1 }
    }
    prev = (whole && c != "")
}
END { exit bad }
' src/*.rs install.sh scripts/*.sh .github/workflows/*.yml Cargo.toml
