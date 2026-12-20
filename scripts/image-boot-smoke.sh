#!/bin/bash
# Boot silex.img under OVMF: UEFI -> loader -> kernel mounts the ext4 root
# partition -> init2 (dashell) as PID1 from disk. Greps the serial log for the
# loader, kernel and userland markers.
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
    printf 'version\nuname -r\ncat /proc/version\necho IMAGE_BOOT_OK\nls /bin | head -n 3\npoweroff -f\n'
) | timeout -s KILL "$TIMEOUT" qemu-system-x86_64 \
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
grep -qF 'booting ferrite via its PVH entry' "$LOG" || { echo "FAIL: loader did not read kernel from ESP" >&2; fail=1; }
grep -qF 'ferrite: mounted root /dev/nvme0n1p2 (ext4)' "$LOG" || { echo "FAIL: kernel did not mount ext4 root partition" >&2; fail=1; }
grep -q 'dashell 0.1.0' "$LOG" || { echo "FAIL: dashell init2 did not run from disk root" >&2; fail=1; }
grep -qF 'Linux version 7.3.6-ferrite' "$LOG" || { echo "FAIL: /proc/version missing" >&2; fail=1; }
grep -qE '^7\.3\.6-ferrite[[:space:]]*$' "$LOG" || { echo "FAIL: uname -r from disk root" >&2; fail=1; }
grep -q '^IMAGE_BOOT_OK' "$LOG" || { echo "FAIL: image boot echo" >&2; fail=1; }

if [ "$fail" = 0 ]; then echo "IMAGE BOOT OK"; else echo "IMAGE BOOT FAILED"; exit 1; fi
