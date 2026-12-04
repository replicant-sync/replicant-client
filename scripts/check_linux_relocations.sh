#!/usr/bin/env bash
# Fails if a Linux static library holds a `push foo@GOTPCREL(%rip)` with an R_X86_64_GOTPCRELX relocation.
#
# GNU ld 2.42 (Ubuntu 24.04) relaxes every GOTPCRELX-relocated `ff` instruction as if it were a call or a jump.
# Newer assemblers (binutils on Ubuntu 26.04) also mark pushes that way, so in an application linked on 24.04 the
# push of a function pointer becomes a call to that function. In 0.8.0 that hit the bundled SQLite: every database
# open called sqlite3_free from sqlite3_overload_function and crashed. The linux-x64 library is built on Ubuntu
# 24.04 for that reason; this check catches a newer toolchain slipping in.
#
# usage: scripts/check_linux_relocations.sh <library.a>...

set -euo pipefail

if [ "$#" -eq 0 ]; then
    echo "usage: $0 <library.a>..." >&2
    exit 2
fi

found=0
for library in "$@"; do
    # objdump -drw prints each relocation on the line after its instruction (-w keeps long instructions on one line).
    count=$(objdump -drw "$library" | awk '
        /\tpushq? +.*\(%rip\)/ { push = 1; next }
        push && /R_X86_64_(REX_)?GOTPCRELX/ { n++ }
        { push = 0 }
        END { print n + 0 }')
    if [ "$count" -ne 0 ]; then
        echo "::error::$library has $count push instructions with R_X86_64_GOTPCRELX, which GNU ld 2.42 links as calls"
        found=1
    fi
done
exit $found
