#!/bin/bash
# Boot Silex with aetheris as /init under QEMU. Usage: silex-boot.sh [--test|--shell]
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(pwd)
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
mode=${1:---test}
if [[ -n ${BOOTTRACE:-} ]]; then
    set -x
fi
case "$mode" in
    --test|--shell|--shell-test) ;;
    *) echo "Usage: $0 [--test|--shell|--shell-test]" >&2; exit 2 ;;
esac
if [[ -z ${FERRITE:-} ]]; then
    cargo build --release
    FERRITE=target/x86_64-unknown-none/release/ferrite
fi
(cd userland/aetheris && cargo build --release)
AETHERIS=userland/aetheris/target/x86_64-unknown-none/release/aetheris
(cd userland/dashell && cargo build --release)
DASHELL=userland/dashell/target/x86_64-unknown-none/release/dashell
(cd userland/apis && cargo build --release)
APIS=userland/apis/target/x86_64-unknown-none/release/apis
(cd userland/kurogane && cargo build --release)
NETTEST=userland/kurogane/target/x86_64-unknown-none/release/nettest
mkdir -p build
vm=$(mktemp -d build/silex-boot.XXXXXXXX)
trap 'rm -rf -- "$vm"' EXIT
mkdir -p "$vm/root"/{bin,dev,etc,proc,sys,tmp}
printf 'silex\n' > "$vm/root/etc/hostname"
cp "$AETHERIS" "$vm/root/init"
chmod 755 "$vm/root/init"
if [[ $mode = --shell || $mode = --shell-test ]]; then
    cp "$APIS" "$vm/root/bin/apis"
    chmod 755 "$vm/root/bin/apis"
    for a in cat ls ps pidof netcat wget poweroff reboot echo env cp free grep head mkdir mv rm sync tail touch uptime wc true false ln chmod date sleep sort uniq df du find xargs kill uname dmesg; do ln -s apis "$vm/root/bin/$a"; done
    cp "$DASHELL" "$vm/root/bin/sh"
    chmod 755 "$vm/root/bin/sh"
    cp "$NETTEST" "$vm/root/bin/nettest"
    chmod 755 "$vm/root/bin/nettest"
fi
if command -v cpio >/dev/null 2>&1; then
    (cd "$vm/root"; find . | sort | cpio -o -H newc -R 0:0 --quiet) > "$vm/root.cpio"
else
    (cd "$vm/root"; find . | sort | python3 "$root/scripts/mkcpio.py") > "$vm/root.cpio"
fi
args=(-machine q35 -accel tcg -cpu max -smp "${SMP:-2}" -m "${MEM:-1G}" -vga std
      -display none -monitor none -serial stdio -no-reboot -nic none
      -device isa-debug-exit,iobase=0xf4,iosize=4 -kernel "$FERRITE" -initrd "$vm/root.cpio")
rc=0
if [[ $mode = --test ]]; then
    timeout -k 2 "${TIMEOUT:-90}" qemu-system-x86_64 "${args[@]}" -append 'console=ttyS0 silex-test timer=periodic' \
        </dev/null > "$vm/serial.log" 2>&1 || rc=$?
    cat "$vm/serial.log"
    grep -q 'mount proc ok' "$vm/serial.log"
    grep -q 'mount sysfs ok' "$vm/serial.log"
    grep -q 'mount devtmpfs ok' "$vm/serial.log"
    grep -q 'hostname ok' "$vm/serial.log"
    grep -q 'signal ok' "$vm/serial.log"
    grep -q 'readdir' "$vm/serial.log"
    grep -q 'init child ok' "$vm/serial.log"
    grep -q 'sleep ok' "$vm/serial.log"
    grep -q 'preempt ok' "$vm/serial.log"
    grep -q 'reaper ok' "$vm/serial.log"
    grep -q 'init ok' "$vm/serial.log"
    grep -q 'init exited with status 0x0' "$vm/serial.log"
elif [[ $mode = --shell-test ]]; then
    (
        sleep 30
        printf 'version\necho SHELL_BOOT_OK\nver\t\napis version\napis echo BEE_WORKS\napis env PIGEON=xx apis env\nuname -r\ndmesg >/dev/null; echo DMESG_RC=$?\nls /bin\ncat /proc/version\nps\napis wc /etc/hostname\napis head -n 1 /etc/hostname\napis grep -c silex /etc/hostname\napis mkdir d1\napis touch d1/f\napis cp d1/f d1/g\napis mv d1/g d1/h\napis ls d1\napis rm -r d1\napis ls d1\napis free\napis uptime\ntrue && echo GUEST_AND_OK\ncat << EOF\nGUEST_HD_OK\nEOF\napis date +%%s\napis sleep 0.1\napis ln -s /bin/cat gcat\napis chmod 755 gcat\napis find /bin -name cat\napis sort /etc/hostname\napis uniq -c /etc/hostname\napis echo a b | apis xargs echo got\napis df /\napis du /etc\napis kill -9 999999\nnettest\napis pidof init\napis pidof nosuch-x\necho PIDOF_RC=$?\n'
        printf '[ -f /bin/sh ] && echo BRACKET_OK\n[ 1 -lt 3 ] && echo NUM_OK\ntest -d /tmp && echo TESTD_OK\n[ ! -f /nope-x ] && echo TESTNOT_OK\nsleep 2 & jobs\n'
        sleep 1
        printf 'fg\n'
        sleep 3
        printf 'sleep 7\n'
        sleep 2
        printf '\032'
        sleep 1
        printf 'jobs\n'
        sleep 1
        printf 'bg\n'
        sleep 1
        printf 'apis sleep 0.2\n'
        sleep 9
        printf 'jobs\nexit\n'
        sleep 3
        printf 'poweroff -f\n'
    ) | timeout -k 2 "${TIMEOUT:-150}" qemu-system-x86_64 "${args[@]}" \
        -append 'console=ttyS0' > "$vm/serial.log" 2>&1 || rc=$?
    cat "$vm/serial.log"
    echo "shell-test qemu rc=$rc"
    set +e
    gfail=0
    grep -q 'dashell 0.1.0' "$vm/serial.log" || { echo "GREPFAIL: dashell-version"; gfail=1; }
    grep -q 'SHELL_BOOT_OK' "$vm/serial.log" || { echo "GREPFAIL: SHELL_BOOT_OK"; gfail=1; }
    grep -q 'aetheris: shell exited, respawning' "$vm/serial.log" || { echo "GREPFAIL: respawn"; gfail=1; }
    grep -q 'apis 0.1.0' "$vm/serial.log" || { echo "GREPFAIL: apis-version"; gfail=1; }
    grep -q '^BEE_WORKS' "$vm/serial.log" || { echo "GREPFAIL: BEE"; gfail=1; }
    grep -q '^PIGEON=xx' "$vm/serial.log" || { echo "GREPFAIL: PIGEON"; gfail=1; }
    grep -q '(ferrite)' "$vm/serial.log" || { echo "GREPFAIL: ferrite"; gfail=1; }
    grep -qE '^ *1 +0 +S +init' "$vm/serial.log" || { echo "GREPFAIL: ps-init"; gfail=1; }
    grep -qE '^ +1 +1 +6 /etc/hostname' "$vm/serial.log" || { echo "GREPFAIL: wc"; gfail=1; }
    grep -q '^silex' "$vm/serial.log" || { echo "GREPFAIL: silex"; gfail=1; }
    grep -q '^1' "$vm/serial.log" || { echo "GREPFAIL: one"; gfail=1; }
    grep -q 'apis: ls: d1: ENOENT' "$vm/serial.log" || { echo "GREPFAIL: ENOENT"; gfail=1; }
    grep -q '^Mem:' "$vm/serial.log" || { echo "GREPFAIL: Mem"; gfail=1; }
    grep -q ' up ' "$vm/serial.log" || { echo "GREPFAIL: uptime"; gfail=1; }
    grep -q '^GUEST_AND_OK' "$vm/serial.log" || { echo "GREPFAIL: AND"; gfail=1; }
    grep -q '^GUEST_HD_OK' "$vm/serial.log" || { echo "GREPFAIL: HD"; gfail=1; }
    grep -qE '^1[0-9]{9}' "$vm/serial.log" || { echo "GREPFAIL: date"; gfail=1; }
    grep -qE '^/bin/cat[[:space:]]*$' "$vm/serial.log" || { echo "GREPFAIL: find-cat"; gfail=1; }
    grep -qE '^silex[[:space:]]*$' "$vm/serial.log" || { echo "GREPFAIL: hostname"; gfail=1; }
    grep -qE '^      1 silex[[:space:]]*$' "$vm/serial.log" || { echo "GREPFAIL: uniq"; gfail=1; }
    grep -qE '^got a b[[:space:]]*$' "$vm/serial.log" || { echo "GREPFAIL: xargs"; gfail=1; }
    grep -qE '^[0-9]+[[:space:]]+/etc[[:space:]]*$' "$vm/serial.log" || { echo "GREPFAIL: du"; gfail=1; }
    grep -qE '[0-9]+% /[[:space:]]*$' "$vm/serial.log" || { echo "GREPFAIL: df"; gfail=1; }
    grep -q 'ESRCH' "$vm/serial.log" || { echo "GREPFAIL: ESRCH"; gfail=1; }
    grep -qE '^7\.3\.6-ferrite[[:space:]]*$' "$vm/serial.log" || { echo "GREPFAIL: uname"; gfail=1; }
    grep -q '^DMESG_RC=0' "$vm/serial.log" || { echo "GREPFAIL: dmesg"; gfail=1; }
    grep -qE '^1[[:space:]]*$' "$vm/serial.log" || { echo "GREPFAIL: pidof-init"; gfail=1; }
    grep -q '^PIDOF_RC=1' "$vm/serial.log" || { echo "GREPFAIL: pidof-rc"; gfail=1; }
    grep -q 'KURO_NET_OK' "$vm/serial.log" || { echo "GREPFAIL: nettest"; gfail=1; }
    grep -q 'KURO_NET_MC_OK' "$vm/serial.log" || { echo "GREPFAIL: mcast"; gfail=1; }
    grep -q '^BRACKET_OK' "$vm/serial.log" || { echo "GREPFAIL: BRACKET"; gfail=1; }
    grep -q '^NUM_OK' "$vm/serial.log" || { echo "GREPFAIL: NUM"; gfail=1; }
    grep -q '^TESTD_OK' "$vm/serial.log" || { echo "GREPFAIL: TESTD"; gfail=1; }
    grep -q '^TESTNOT_OK' "$vm/serial.log" || { echo "GREPFAIL: TESTNOT"; gfail=1; }
    grep -q 'Running  sleep 2 &' "$vm/serial.log" || { echo "GREPFAIL: jobs-running"; gfail=1; }
    test "$(grep -c 'sleep 2 &' "$vm/serial.log")" -ge 2 || { echo "GREPFAIL: fg-echo"; gfail=1; }
    grep -q 'Stopped  sleep 7' "$vm/serial.log" || { echo "GREPFAIL: stopped"; gfail=1; }
    test "$(grep -c 'sleep 7 &' "$vm/serial.log")" -ge 1 || { echo "GREPFAIL: bg-echo"; gfail=1; }
    grep -q 'Done  sleep 7' "$vm/serial.log" || { echo "GREPFAIL: done"; gfail=1; }
    echo "shell-test greps gfail=$gfail"
    set -e
    if [[ $gfail != 0 ]]; then exit 9; fi
else
    qemu-system-x86_64 "${args[@]}" -append 'console=ttyS0' || rc=$?
fi
if [[ $mode = --shell-test ]]; then
    [[ $rc = 0 || $rc = 1 || $rc = 124 ]] || exit "$rc"
else
    [[ $rc = 0 || $rc = 1 ]] || exit "$rc"
fi
