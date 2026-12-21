#!/bin/bash
# Simulate what happens when the user writes our ISO or IMG to a USB stick
# (Rufus DD mode or plain dd): the image is attached to qemu as a USB mass
# storage device and OVMF boots from its ESP partition.
#   usb-boot-smoke.sh iso   -> silex.iso as a USB stick: live system boots
#   usb-boot-smoke.sh img   -> silex.img as a USB stick: root=PARTUUID finds
#                              the ext4 partition on the very same stick
set -euo pipefail
cd "$(dirname "$0")/.."

MODE="${1:-iso}"
case "$MODE" in
    iso) IMG="silex.iso";   READY='silex live system ready';    FAILGUEST=1 ;;
    img) IMG="silex.img";   READY='mounted root';               FAILGUEST=0 ;;
    *) echo "usage: $0 iso|img" >&2; exit 2 ;;
esac
[ -f "$IMG" ] || { echo "no $IMG (build it first)" >&2; exit 1; }

TIMEOUT="${TIMEOUT:-420}"
SMP="${SMP:-2}"
MEM="${MEM:-2048}"
OVMFDIR="${OVMFDIR:-/usr/share/OVMF}"
[ -f "$OVMFDIR/OVMF_CODE_4M.fd" ] || OVMFDIR=/home/z/my-project/.toolchain/host-tools/usr/share/OVMF
CODE="$OVMFDIR/OVMF_CODE_4M.fd"
HOSTBIN="${HOSTBIN:-/home/z/my-project/.toolchain/host-tools/bin}"
export LD_LIBRARY_PATH="${LD_LIBRARY_PATH:+$LD_LIBRARY_PATH:}$HOSTBIN/../usr/lib/x86_64-linux-gnu:$HOSTBIN/../lib/x86_64-linux-gnu"
QEMU="${QEMU:-$(command -v qemu-system-x86_64 || echo "$HOSTBIN/qemu-system-x86_64")}"

DIR=$(mktemp -d /tmp/silex-usbboot.XXXXXX)
# keep $DIR for debugging: LOG=$DIR/serial.log
cp "${OVMFDIR}/OVMF_VARS_4M.fd" "$DIR/vars.fd" 2>/dev/null || cp "${OVMFDIR}/OVMF_VARS.fd" "$DIR/vars.fd"
LOG="$DIR/serial.log"

rc=0
(
    i=0
    while [ $i -lt 200 ] && ! grep -q "$READY" "$LOG" 2>/dev/null; do
        sleep 2
        i=$((i + 1))
    done
    sleep 3
    printf 'echo USB_SHELL_OK\nuname -r\nsleep 6\npoweroff -f\n'
) | timeout -s KILL "$TIMEOUT" "$QEMU" \
    -machine q35 -accel tcg -cpu max,+vmx -smp "$SMP" -m "$MEM" \
    -drive "if=pflash,format=raw,readonly=on,file=$CODE" \
    -drive "if=pflash,format=raw,file=$DIR/vars.fd" \
    -display none -monitor none -serial stdio -no-reboot -nic none \
    -device isa-debug-exit,iobase=0xf4,iosize=4 \
    -device qemu-xhci,id=xhci \
    -drive "if=none,format=raw,id=stick,file=$IMG,media=disk" \
    -device usb-storage,drive=stick,bootindex=0,bus=xhci.0 > "$LOG" 2>&1 || rc=$?

tail -3 "$LOG"
echo "usb-boot($MODE) qemu rc=$rc"

fail=0
grep -q 'booting ferrite via its PVH entry' "$LOG" || { echo "FAIL: loader did not start from USB ESP" >&2; fail=1; }
grep -q "$READY" "$LOG" || { echo "FAIL: $READY not reached" >&2; fail=1; }
if [ "$MODE" = iso ]; then
    # on a stick the loader reads the kernel from the GPT ESP FAT volume
    grep -q 'read \\EFI\\ferrite' "$LOG" || { echo "FAIL: loader did not read the kernel" >&2; fail=1; }
    grep -q 'shizoley: VMX unavailable on this cpu' "$LOG" || { echo "FAIL: shizoley probe missing" >&2; fail=1; }
fi
grep -q '^USB_SHELL_OK' "$LOG" || { echo "FAIL: live shell did not answer" >&2; fail=1; }

if [ "$fail" = 0 ]; then echo "USB BOOT OK ($MODE)"; else echo "USB BOOT FAILED ($MODE)"; exit 1; fi
