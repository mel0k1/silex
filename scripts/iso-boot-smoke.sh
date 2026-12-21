#!/bin/bash
# Boot silex.iso under OVMF in qemu (TCG) and check the full chain: the El
# Torito loader reads the kernel/initramfs from our own ISO9660 writer, the
# kernel unpacks the live initramfs, the shizoley probe runs and the BusyBox
# shell answers on the serial console. Under TCG there is no VMX, so the
# hypervisor selftest and the guest boot are expected to be skipped.
set -euo pipefail
cd "$(dirname "$0")/.."
R="$PWD"

TIMEOUT="${TIMEOUT:-420}"
SMP="${SMP:-2}"
MEM="${MEM:-2048}"
OVMFDIR="${OVMFDIR:-/usr/share/OVMF}"
[ -f "$OVMFDIR/OVMF_CODE_4M.fd" ] || OVMFDIR=/home/z/my-project/.toolchain/host-tools/usr/share/OVMF
CODE="$OVMFDIR/OVMF_CODE_4M.fd"
HOSTBIN="${HOSTBIN:-/home/z/my-project/.toolchain/host-tools/bin}"
QEMU="${QEMU:-$(command -v qemu-system-x86_64 || echo "$HOSTBIN/qemu-system-x86_64")}"
export LD_LIBRARY_PATH="${LD_LIBRARY_PATH:+$LD_LIBRARY_PATH:}$HOSTBIN/../usr/lib/x86_64-linux-gnu:$HOSTBIN/../lib/x86_64-linux-gnu"

IMG="${IMG:-silex.iso}"
[ -f "$IMG" ] || bash scripts/mkiso.sh

DIR=$(mktemp -d /tmp/silex-isoboot.XXXXXX)
trap 'rm -rf "$DIR"' EXIT
cp "${OVMFDIR}/OVMF_VARS_4M.fd" "$DIR/vars.fd" 2>/dev/null || cp "${OVMFDIR}/OVMF_VARS.fd" "$DIR/vars.fd"
LOG="$DIR/serial.log"

rc=0
(
    i=0
    while [ $i -lt 200 ] && ! grep -q 'silex live system ready' "$LOG" 2>/dev/null; do
        sleep 2
        i=$((i + 1))
    done
    sleep 2
    printf 'echo ISO_SHELL_OK\nuname -r\nls /bzImage /initrd.img\nsleep 8\npoweroff -f\n'
) | timeout -s KILL "$TIMEOUT" "$QEMU" \
    -machine q35 -accel tcg -cpu max,+vmx -smp "$SMP" -m "$MEM" \
    -drive "if=pflash,format=raw,readonly=on,file=$CODE" \
    -drive "if=pflash,format=raw,file=$DIR/vars.fd" \
    -display none -monitor none -serial stdio -no-reboot -nic none \
    -device isa-debug-exit,iobase=0xf4,iosize=4 \
    -cdrom "$IMG" > "$LOG" 2>&1 || rc=$?

tail -3 "$LOG"
echo "iso-boot qemu rc=$rc"

fail=0
grep -q 'booting ferrite via its PVH entry' "$LOG" || { echo "FAIL: loader did not start" >&2; fail=1; }
grep -q 'read \\EFI\\ferrite\\ferrite' "$LOG" || { echo "FAIL: loader did not read kernel from the ISO (own iso9660 reader)" >&2; fail=1; }
grep -q 'initramfs: 15 entries' "$LOG" || { echo "FAIL: kernel did not unpack the live initramfs" >&2; fail=1; }
grep -q 'silex live system ready' "$LOG" || { echo "FAIL: live system did not come up" >&2; fail=1; }
grep -q 'shizoley: VMX unavailable on this cpu' "$LOG" || { echo "FAIL: shizoley probe did not run" >&2; fail=1; }
grep -q 'shizoley: no VMX on this cpu — guest boot skipped' "$LOG" || { echo "FAIL: guest boot was not skipped gracefully" >&2; fail=1; }
grep -q '^ISO_SHELL_OK' "$LOG" || { echo "FAIL: live shell did not answer" >&2; fail=1; }

if [ "$fail" = 0 ]; then echo "ISO BOOT OK"; else echo "ISO BOOT FAILED"; exit 1; fi
