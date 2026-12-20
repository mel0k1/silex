#!/bin/bash
# Host smoke for the aetheris /etc/init.conf service table: parse a sample
# config and run every service once (aetheris initconf-test PATH).
set -u
cd "$(dirname "$0")/.."
AETHERIS="${AETHERIS:-userland/aetheris/target/x86_64-unknown-none/debug/aetheris}"
[ -x "$AETHERIS" ] || (cd userland/aetheris && cargo build -q) || exit 1
CONF=$(mktemp /tmp/aetheris-initconf.XXXXXX)
trap 'rm -f "$CONF"' EXIT
cat > "$CONF" <<'EOF'
# sample silex init config
console: /bin/echo HELLO_FROM_INIT_CONF
green: /bin/true
crasher: /bin/false
EOF
OUT=$("$AETHERIS" initconf-test "$CONF" 2>&1)
rc=$?
echo "$OUT"
fail=0
grep -q 'svc console -> /bin/echo' <<<"$OUT" || { echo "FAIL: console parse" >&2; fail=1; }
grep -q 'HELLO_FROM_INIT_CONF' <<<"$OUT" || { echo "FAIL: service stdout" >&2; fail=1; }
grep -q '^rc 1$' <<<"$OUT" || { echo "FAIL: crasher rc" >&2; fail=1; }
grep -q '^initconf ok$' <<<"$OUT" || { echo "FAIL: initconf ok" >&2; fail=1; }
[ "$rc" = 0 ] || { echo "FAIL: exit rc=$rc" >&2; fail=1; }
[ "$fail" = 0 ] && echo "INITCONF HOST SMOKE OK" || { echo "INITCONF HOST SMOKE FAILED"; exit 1; }
