#!/bin/sh
# pivot_root smoke: boot with aetheris in initramfs, mount ext4 NVMe rootfs,
# pivot_root into it and exec /init2 from the disk (no kernel root= swap).
# The disk rootfs is fully Silex: dashell as the shell, apis with all applet
# symlinks, aetheris only in the initramfs. No busybox on host or guest.
# Boot is TCG-only so it runs everywhere (CI included).
set -e
cd "$(dirname "$0")/.."

SMP=${SMP:-2}
MEM=${MEM:-1G}
PROFILE=${PROFILE:-release}
TIMEOUT=${TIMEOUT:-240}
DIR=build/pivot-root
ROOT=$(pwd)
mkdir -p "$DIR"

if [ "$PROFILE" = release ]; then
    cargo build -q --release
    KBIN=target/x86_64-unknown-none/release/ferrite
else
    cargo build -q
    KBIN=target/x86_64-unknown-none/debug/ferrite
fi
DASHELL=userland/dashell/target/x86_64-unknown-none/release/dashell
APIS=userland/apis/target/x86_64-unknown-none/release/apis

(cd userland/aetheris && cargo build --release)
(cd userland/dashell && cargo build --release)
(cd userland/apis && cargo build --release)
AETHERIS=userland/aetheris/target/x86_64-unknown-none/release/aetheris

WORK=$(mktemp -d /tmp/ferrite-pivot.XXXXXX)
trap 'rm -rf "$WORK"' EXIT

# 1. whole-disk ext4 rootfs image seeded from a host directory
ROOT_SRC="$WORK/rootfs"
mkdir -p "$ROOT_SRC/bin" "$ROOT_SRC/dev" "$ROOT_SRC/proc" "$ROOT_SRC/sys" "$ROOT_SRC/etc" "$ROOT_SRC/old"
cp "$DASHELL" "$ROOT_SRC/init2"
cp "$DASHELL" "$ROOT_SRC/bin/dashell"
cp "$APIS" "$ROOT_SRC/bin/apis"
chmod 755 "$ROOT_SRC/init2" "$ROOT_SRC/bin/dashell" "$ROOT_SRC/bin/apis"
ln -s dashell "$ROOT_SRC/bin/sh"
for a in cat ls ps echo env wc head tail grep mkdir touch rm cp mv sync free uptime true false poweroff reboot ln chmod date sleep sort uniq df du find xargs kill uname dmesg; do
    ln -s apis "$ROOT_SRC/bin/$a"
done
printf 'silex\n' > "$ROOT_SRC/etc/hostname"
printf 'PIVOT_EXT4_ROOT_OK=1\n' > "$ROOT_SRC/rootfs.marker"
printf 'echo SCRIPT_APIS_OK\napis echo SCRIPT_FROM_DISK_OK\ntrue && echo SCRIPT_AND_OK\ncat << EOF\nSCRIPT_HD_OK\nEOF\ncat << EOF | wc -l\np\nq\nEOF\napis find /etc -name smoke.sh\napis sort /etc/hostname\nfalse || echo SCRIPT_OR_OK\n' > "$ROOT_SRC/etc/smoke.sh"
chmod 755 "$ROOT_SRC/etc/smoke.sh"

DISK_IMG="$DIR/pivot-disk.img"
truncate -s 96M "$DISK_IMG"
mkfs.ext4 -q -F -O ^has_journal,^metadata_csum -d "$ROOT_SRC" "$DISK_IMG"

# 2. initramfs with aetheris only
INITRD="$DIR/pivot.cpio"
mkdir -p "$WORK/cpio"
cp "$AETHERIS" "$WORK/cpio/init"
chmod 755 "$WORK/cpio/init"
if command -v cpio >/dev/null 2>&1; then
    (cd "$WORK/cpio"; find . | sort | cpio -o -H newc -R 0:0 --quiet) > "$INITRD"
else
    (cd "$WORK/cpio"; find . | sort | python3 "$ROOT/scripts/mkcpio.py") > "$INITRD"
fi

# 3. boot under TCG with initramfs + NVMe disk
LOG="$DIR/pivot.log"
rm -f "$LOG"
( i=0; while [ $i -lt 150 ] && ! grep -q 'pivot exec' "$LOG" 2>/dev/null; do sleep 2; i=$((i+1)); done; sleep 1; printf 'version\nuname -r\ndmesg >/dev/null; echo PIVOT_DMESG_RC=$?\napis echo PIVOT_APIS_OK\ncat /rootfs.marker\nwc -l /etc/hostname\nmkdir /d1\ntouch /d1/f1\ncp /rootfs.marker /f2\ncat /f2\nls /d1\ndashell /etc/smoke.sh\nrm -r /d1\nrm /f2\nls /d1\nls /f2\npoweroff\n' ) | timeout -s KILL "$TIMEOUT" qemu-system-x86_64 \
    -machine q35 -accel tcg -cpu "${QEMU_CPU:-max}" -smp "$SMP" -m "$MEM" \
    -display none -monitor none -serial stdio -no-reboot -nic none \
    -device isa-debug-exit,iobase=0xf4,iosize=4 \
    -drive "id=nv0,file=$DISK_IMG,format=raw,if=none" \
    -device nvme,drive=nv0,serial=ferritepiv \
    -kernel "$KBIN" -initrd "$INITRD" \
    -append "console=ttyS0 silex-pivot pivotroot=/dev/nvme0n1 init=/init nvme.rw=SERIAL=ferritepiv" \
    > "$LOG" 2>&1 || rc=$?
echo "QEMU_RC=$rc"
cat "$LOG"

grep -q 'pivot mount ok' "$LOG" || { echo "FAIL: ext4 mount by init failed" >&2; exit 1; }
grep -q 'pivot ok' "$LOG" || { echo "FAIL: pivot_root failed" >&2; exit 1; }
grep -q 'pivot exec' "$LOG" || { echo "FAIL: exec from new root missing" >&2; exit 1; }
grep -q 'dashell 0.1.0' "$LOG" || { echo "FAIL: dashell binary did not run from ext4 root" >&2; exit 1; }
grep -qE '^7\.3\.6-ferrite[[:space:]]*$' "$LOG" || { echo "FAIL: uname -r from disk root" >&2; exit 1; }
grep -q 'PIVOT_DMESG_RC=0' "$LOG" || { echo "FAIL: dmesg from disk root" >&2; exit 1; }
grep -q 'PIVOT_APIS_OK' "$LOG" || { echo "FAIL: apis echo from disk root" >&2; exit 1; }
grep -q 'PIVOT_EXT4_ROOT_OK=1' "$LOG" || { echo "FAIL: apis cat from disk root" >&2; exit 1; }
grep -q '1 /etc/hostname' "$LOG" || { echo "FAIL: apis wc from disk root" >&2; exit 1; }
grep -q 'f1' "$LOG" || { echo "FAIL: apis ls from disk root" >&2; exit 1; }
grep -q 'SCRIPT_APIS_OK' "$LOG" || { echo "FAIL: dashell script mode from disk" >&2; exit 1; }
grep -q 'SCRIPT_FROM_DISK_OK' "$LOG" || { echo "FAIL: apis inside dashell script from disk" >&2; exit 1; }
[ "$(grep -c 'PIVOT_EXT4_ROOT_OK=1' "$LOG")" -ge 2 ] || { echo "FAIL: apis cp+cat from disk root" >&2; exit 1; }
grep -q 'ENOENT' "$LOG" || { echo "FAIL: apis rm left files behind" >&2; exit 1; }
grep -q 'SCRIPT_AND_OK' "$LOG" || { echo "FAIL: dashell && from disk script" >&2; exit 1; }
grep -q 'SCRIPT_HD_OK' "$LOG" || { echo "FAIL: dashell heredoc from disk script" >&2; exit 1; }
grep -qE '^ +2[[:space:]]*$' "$LOG" || { echo "FAIL: heredoc pipe wc from disk script" >&2; exit 1; }
grep -qE '^/etc/smoke.sh[[:space:]]*$' "$LOG" || { echo "FAIL: apis find from disk" >&2; exit 1; }
grep -qE '^silex[[:space:]]*$' "$LOG" || { echo "FAIL: apis sort from disk" >&2; exit 1; }
grep -q 'SCRIPT_OR_OK' "$LOG" || { echo "FAIL: dashell || from disk script" >&2; exit 1; }
echo "PASS: pivot_root into ext4 NVMe rootfs, dashell and apis served from disk, no busybox"
