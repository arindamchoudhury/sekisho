#!/bin/sh
# Any fault of the gate itself lets Claude Code finish.
gate="${0%/*}/gate.py"
[ -f "$gate" ] || exit 0
command -v python >/dev/null 2>&1 || exit 0
python "$gate"
[ $? -eq 2 ] && exit 2
exit 0
