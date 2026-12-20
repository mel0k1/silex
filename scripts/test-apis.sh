#!/bin/bash
# Host functional tests for apis applets (runs plain syscalls, works on Linux).
set -u
cd "$(dirname "$0")/.."
APIS=target/x86_64-unknown-none/release/apis
[ -x "$APIS" ] || APIS=userland/apis/target/x86_64-unknown-none/release/apis
T=$(mktemp -d /tmp/apis-test.XXXXXX)
fail=0
chk() { # chk <name> <expected> <actual>
    if [[ "$2" == "$3" ]]; then
        echo "ok $1"
    else
        echo "FAIL $1: expected [$2] got [$3]"
        fail=1
    fi
}
chkrc() { # chkrc <name> <expected_rc> <cmd...>
    local name=$1 want=$2
    shift 2
    "$@" >/dev/null 2>&1
    chk "$name" "$want" "$?"
}

# fixtures
printf 'alpha beta\ngamma delta\nalpha again\nepsilon\n' > "$T/w.txt"       # 4 lines, 8 words, 44 bytes
printf 'AAA\nbbb\nAaa ccc\n' > "$T/case.txt"
seq 1 5000 > "$T/big.txt"                                                   # 5000 lines, > 64K? ~28K bytes
python3 -c "print('\n'.join(str(i) for i in range(1,20001)))" > "$T/huge.txt"  # ~108K bytes → ring path

# wc
out=$("$APIS" wc "$T/w.txt"); chk "wc-all" "      4       7      43 $T/w.txt" "$out"
out=$("$APIS" wc -l "$T/w.txt"); chk "wc-l" "      4 $T/w.txt" "$out"
out=$("$APIS" wc -lw "$T/w.txt"); chk "wc-lw" "      4       7 $T/w.txt" "$out"
out=$(printf 'one two\nthree\n' | "$APIS" wc); chk "wc-stdin" "      2       3      14" "$out"
out=$("$APIS" wc "$T/w.txt" "$T/case.txt"); last=$(echo "$out" | tail -1)
chk "wc-total" "total" "$(echo "$last" | awk '{print $4}')"

# head
out=$("$APIS" head -n 2 "$T/w.txt"); chk "head-2" "alpha beta
gamma delta" "$out"
out=$("$APIS" head "$T/w.txt"); chk "head-def" "$(cat "$T/w.txt")" "$out"
out=$("$APIS" head -3 "$T/w.txt"); chk "head-3" "$(head -3 "$T/w.txt")" "$out"
printf 'noeol' | "$APIS" head -n 1 > "$T/h.out"; chk "head-partial" "noeol" "$(cat "$T/h.out")"
out=$(printf 'a\nb\nc\n' | "$APIS" head -n 0); chk "head-zero" "" "$out"

# tail
out=$("$APIS" tail -n 2 "$T/w.txt"); chk "tail-2" "alpha again
epsilon" "$out"
out=$("$APIS" tail "$T/w.txt"); chk "tail-def" "$(cat "$T/w.txt")" "$out"
out=$("$APIS" tail -1 "$T/w.txt"); chk "tail-1" "epsilon" "$out"
printf 'x\ny\nz' | "$APIS" tail -n 2 > "$T/t.out"; chk "tail-noeol" "y
z" "$(cat "$T/t.out")"
out=$("$APIS" tail -n 2 "$T/huge.txt"); chk "tail-huge" "20000" "$(echo "$out" | tail -1)"
chk "tail-huge-lines" "2" "$(echo "$out" | wc -l)"

# grep
out=$("$APIS" grep alpha "$T/w.txt"); chk "grep" "alpha beta
alpha again" "$out"
chkrc "grep-rc1" 1 "$APIS" grep zzz "$T/w.txt"
chkrc "grep-rc0" 0 "$APIS" grep alpha "$T/w.txt"
out=$("$APIS" grep -i aaa "$T/case.txt"); chk "grep-i" "AAA
Aaa ccc" "$out"
out=$("$APIS" grep -v alpha "$T/w.txt"); chk "grep-v" "gamma delta
epsilon" "$out"
out=$("$APIS" grep -n alpha "$T/w.txt"); chk "grep-n" "1:alpha beta
3:alpha again" "$out"
out=$("$APIS" grep -c alpha "$T/w.txt"); chk "grep-c" "2" "$out"
"$APIS" grep -q alpha "$T/w.txt" >/dev/null 2>&1; chk "grep-q-rc" "0" "$?"
out=$("$APIS" grep alpha "$T/w.txt" "$T/case.txt" | head -1); chk "grep-multi" "$T/w.txt:alpha beta" "$out"
chkrc "grep-nopat" 2 "$APIS" grep

# mkdir
"$APIS" mkdir "$T/d1"; chkrc "mkdir" 0 test -d "$T/d1"
"$APIS" mkdir "$T/d1"; chk "mkdir-eexist" "1" "$?"
"$APIS" mkdir -p "$T/d1"; chk "mkdir-p-exist" "0" "$?"
"$APIS" mkdir -p "$T/d2/a/b"; chkrc "mkdir-p" 0 test -d "$T/d2/a/b"

# touch
"$APIS" touch "$T/f1"; chkrc "touch-create" 0 test -f "$T/f1"
sleep 1
"$APIS" touch "$T/f1"
m1=$(stat -c %Y "$T/f1")
"$APIS" touch "$T/f1"
m2=$(stat -c %Y "$T/f1")
if [ "$m2" -ge "$m1" ]; then echo "ok touch-mtime"; else echo "FAIL touch-mtime"; fail=1; fi

# rm
"$APIS" rm "$T/f1"; chkrc "rm-file" 1 test -f "$T/f1"
"$APIS" rm "$T/d1"; chk "rm-dir-norec" "1" "$?"
"$APIS" rm -r "$T/d2"; chkrc "rm-rec" 1 test -d "$T/d2"
"$APIS" rm -f "$T/nope"; chk "rm-f-missing" "0" "$?"
"$APIS" rm "$T/nope"; chk "rm-missing" "1" "$?"

# cp
"$APIS" cp "$T/w.txt" "$T/w2.txt"; chk "cp-file" "$(cat "$T/w.txt")" "$(cat "$T/w2.txt")"
mkdir -p "$T/dd"; "$APIS" cp "$T/w.txt" "$T/dd"; chk "cp-todir" "$(cat "$T/w.txt")" "$(cat "$T/dd/w.txt")"
mode1=$(stat -c %a "$T/case.txt")
"$APIS" cp "$T/case.txt" "$T/cc1"; chk "cp-mode" "$mode1" "$(stat -c %a "$T/cc1")"
mkdir -p "$T/src/sub"; echo deep > "$T/src/sub/d.txt"; echo top > "$T/src/t.txt"
"$APIS" cp -r "$T/src" "$T/dst"
chk "cp-r" "deep" "$(cat "$T/dst/sub/d.txt")"
chk "cp-r2" "top" "$(cat "$T/dst/t.txt")"
"$APIS" cp "$T/src"; chk "cp-noargs" "1" "$?"

# mv
echo moved > "$T/m1.txt"
"$APIS" mv "$T/m1.txt" "$T/m2.txt"; chk "mv" "moved" "$(cat "$T/m2.txt")"
chkrc "mv-gone" 1 test -f "$T/m1.txt"
mkdir -p "$T/md"
"$APIS" mv "$T/m2.txt" "$T/md"; chk "mv-todir" "moved" "$(cat "$T/md/m2.txt")"
echo a > "$T/x1"; echo b > "$T/x2"
"$APIS" mv "$T/x1" "$T/x2" "$T/md"; chk "mv-multi" "a b" "$(cat "$T/md/x1") $(cat "$T/md/x2")"

# uname
out=$("$APIS" uname); chk "uname-s" "$(uname -s)" "$out"
out=$("$APIS" uname -r); chk "uname-r" "$(uname -r)" "$out"
out=$("$APIS" uname -m); chk "uname-m" "$(uname -m)" "$out"
out=$("$APIS" uname -n); chk "uname-n" "$(uname -n)" "$out"
"$APIS" uname -a | grep -q "$(uname -r)"; chk "uname-a" "0" "$?"
chkrc "uname-badopt" 1 "$APIS" uname -q

# dmesg (kernel ring; restricted hosts fail with EPERM — accept 0 or 1)
"$APIS" dmesg >/dev/null 2>&1; drc=$?
if [ "$drc" = 0 ] || [ "$drc" = 1 ]; then echo "ok dmesg-rc"; else echo "FAIL dmesg-rc: $drc"; fail=1; fi
if [ "$drc" = 0 ]; then
    "$APIS" dmesg | grep -q 'Linux'; chk "dmesg-content" "0" "$?"
fi

# sync / free / uptime / version / usage
"$APIS" sync; chk "sync" "0" "$?"
"$APIS" free | head -1 | grep -q 'total'; chk "free-hdr" "0" "$?"
"$APIS" free | grep -q '^Mem:'; chk "free-mem" "0" "$?"
"$APIS" uptime | grep -qE ' up .+ load average: '; chk "uptime" "0" "$?"
"$APIS" version | grep -q 'apis 0.1.0'; chk "version" "0" "$?"
"$APIS" 2>&1 | grep -q 'xargs$'; chk "usage" "0" "$?"
"$APIS" 2>&1 | grep -q 'dmesg'; chk "usage-dmesg" "0" "$?"

rm -rf "$T"
if [ "$fail" = 0 ]; then echo "ALL PASS"; else echo "SOME FAILED"; exit 1; fi
