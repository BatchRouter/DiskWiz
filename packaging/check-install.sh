#!/usr/bin/env bash
# BuildWiz runs this after install.sh, with the installed diskwiz and its home folder.
set -euo pipefail
program=$1 home=$2
if [[ "$(uname -s)" == Darwin ]]; then
    app=$home/Applications/DiskWiz.app/Contents/MacOS
    for command in diskwiz dwz; do
        test -L "${program%/*}/$command"
        test "${program%/*}/$command" -ef "$app/$command"
    done
    exit
fi
bash "$BUILDWIZ/linux/window.sh" '^DiskWiz$' "$program"
bash "$BUILDWIZ/linux/window.sh" '^DiskWiz$' "${program%/*}/dwz" desktop
