#!/bin/bash
# Boot silex.img under OVMF: UEFI -> loader -> kernel mounts the ext4 root
# partition -> aetheris as PID1 reads /etc/init.conf and supervises services
# (console shell from config, respawn + throttle). Greps the serial log.
set -u
cd "$(dirname "$0")/.."
R="$PWD"

IMG="${IMG:-silex.img}"
[ -f "$IMG" ] || { bash scripts/mkimage.sh >/dev/null || exit 1; }
OVMFDIR="${OVMFDIR:-/usr/share/OVMF}"
[ -f "$OVMFDIR/OVMF_CODE_4M.fd" ] || OVMFDIR=/home/z/my-project/.toolchain/host-tools/usr/share/OVMF
CODE="$OVMFDIR/OVMF_CODE_4M.fd"
[ -f "$CODE" ] || CODE="$OVMFDIR/OVMF_CODE.fd"

TIMEOUT="${TIMEOUT:-420}"
SMP="${SMP:-2}"
MEM="${MEM:-1024}"
HOSTBIN="${HOSTBIN:-/home/z/my-project/.toolchain/host-tools/bin}"
export LD_LIBRARY_PATH="${LD_LIBRARY_PATH:+$LD_LIBRARY_PATH:}$HOSTBIN/../usr/lib/x86_64-linux-gnu:$HOSTBIN/../lib/x86_64-linux-gnu"
QEMU="${QEMU:-$(command -v qemu-system-x86_64 || echo "$HOSTBIN/qemu-system-x86_64")}"
DIR=$(mktemp -d /tmp/silex-imgboot.XXXXXX)
trap 'rm -rf "$DIR"' EXIT
cp "${OVMFDIR}/OVMF_VARS_4M.fd" "$DIR/vars.fd" 2>/dev/null || cp "${OVMFDIR}/OVMF_VARS.fd" "$DIR/vars.fd"
LOG="$DIR/serial.log"

rc=0
(
    i=0
    while [ $i -lt 160 ] && ! grep -q 'mounted root' "$LOG" 2>/dev/null; do
        sleep 2
        i=$((i + 1))
    done
    sleep 2
    printf 'echo CONF_SHELL_OK\nversion\nexit\n'
    # wait until the console service actually respawned before probing it
    j=0
    while [ $j -lt 120 ] && ! grep -q 'console exited, respawning' "$LOG" 2>/dev/null; do
        sleep 1
        j=$((j + 1))
    done
    sleep 2
    printf 'echo RESPAWN_OK\nuname -r\ncat /proc/version\nsleep 12\npoweroff -f\n'
) | timeout -s KILL "$TIMEOUT" "$QEMU" \
    -machine q35 -accel tcg -cpu max -smp "$SMP" -m "$MEM" \
    -drive "if=pflash,format=raw,readonly=on,file=$CODE" \
    -drive "if=pflash,format=raw,file=$DIR/vars.fd" \
    -display none -monitor none -serial stdio -no-reboot -nic none \
    -device isa-debug-exit,iobase=0xf4,iosize=4 \
    -drive "id=nv0,file=$IMG,format=raw,if=none" \
    -device nvme,drive=nv0,serial=ferritepiv \
    > "$LOG" 2>&1 || rc=$?

cat "$LOG"
echo "image-boot qemu rc=$rc"

fail=0
# serial lines from concurrent services interleave, so greps match on stable
# suffixes and counts rather than full line prefixes
grep -qF 'booting ferrite via its PVH entry' "$LOG" || { echo "FAIL: loader did not read kernel from ESP" >&2; fail=1; }
grep -qF 'ferrite: mounted root /dev/nvme0n1p2 (ext4)' "$LOG" || { echo "FAIL: kernel did not mount ext4 root partition" >&2; fail=1; }
grep -qF 'init.conf: 3 services' "$LOG" || { echo "FAIL: init.conf service table" >&2; fail=1; }
[ "$(grep -ac 'greeter started' "$LOG")" -ge 1 ] || { echo "FAIL: greeter service start" >&2; fail=1; }
[ "$(grep -ac '^AETHERIS_GREETER_OK' "$LOG")" -ge 1 ] || { echo "FAIL: greeter service stdout" >&2; fail=1; }
[ "$(grep -ac 'stopped after 5 fast exits' "$LOG")" -ge 2 ] || { echo "FAIL: fast-exit services never stopped (throttle)" >&2; fail=1; }
grep -q '^CONF_SHELL_OK' "$LOG" || { echo "FAIL: shell from init.conf config" >&2; fail=1; }
grep -qF 'console exited, respawning' "$LOG" || { echo "FAIL: console respawn after exit" >&2; fail=1; }
grep -q '^RESPAWN_OK' "$LOG" || { echo "FAIL: respawned console answered" >&2; fail=1; }
grep -q 'dashell 0.1.0' "$LOG" || { echo "FAIL: dashell did not run" >&2; fail=1; }
grep -qF 'Linux version 7.3.6-ferrite' "$LOG" || { echo "FAIL: /proc/version missing" >&2; fail=1; }
grep -qE '^7\.3\.6-ferrite[[:space:]]*$' "$LOG" || { echo "FAIL: uname -r from disk root" >&2; fail=1; }

if [ "$fail" = 0 ]; then echo "IMAGE BOOT OK"; else echo "IMAGE BOOT FAILED"; exit 1; fi
