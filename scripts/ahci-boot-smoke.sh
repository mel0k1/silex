#!/bin/sh
# AHCI smoke: same pivot_root path as pivot-root-smoke.sh but the ext4 rootfs
# disk hangs off an ICH9-AHCI SATA controller instead of NVMe, so the ahci
# driver (sda + GPT scan) is what serves the disk root. TCG-only, CI-friendly.
set -e
cd "$(dirname "$0")/.."

SMP=${SMP:-2}
MEM=${MEM:-1G}
PROFILE=${PROFILE:-release}
TIMEOUT=${TIMEOUT:-240}
DIR=build/ahci-boot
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

WORK=$(mktemp -d /tmp/ferrite-ahci.XXXXXX)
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
printf 'AHCI_EXT4_ROOT_OK=1\n' > "$ROOT_SRC/rootfs.marker"

DISK_IMG="$DIR/ahci-disk.img"
truncate -s 96M "$DISK_IMG"
mkfs.ext4 -q -F -O ^has_journal,^metadata_csum -d "$ROOT_SRC" "$DISK_IMG"

# 2. initramfs with aetheris only
INITRD="$DIR/ahci.cpio"
mkdir -p "$WORK/cpio"
cp "$AETHERIS" "$WORK/cpio/init"
chmod 755 "$WORK/cpio/init"
if command -v cpio >/dev/null 2>&1; then
    (cd "$WORK/cpio"; find . | sort | cpio -o -H newc -R 0:0 --quiet) > "$INITRD"
else
    (cd "$WORK/cpio"; find . | sort | python3 "$ROOT/scripts/mkcpio.py") > "$INITRD"
fi

# 3. boot under TCG: ext4 disk on an explicit ICH9-AHCI controller
LOG="$DIR/ahci.log"
rm -f "$LOG"
( i=0; while [ $i -lt 150 ] && ! grep -q 'pivot exec' "$LOG" 2>/dev/null; do sleep 2; i=$((i+1)); done; sleep 1; printf 'version\nuname -r\ndmesg >/dev/null; echo AHCI_DMESG_RC=$?\napis echo AHCI_APIS_OK\ncat /rootfs.marker\nwc -l /etc/hostname\nmkdir /d1\ntouch /d1/f1\ncp /rootfs.marker /f2\ncat /f2\nls /d1\nrm -r /d1\nrm /f2\nls /d1\nls /f2\npoweroff\n' ) | timeout -s KILL "$TIMEOUT" qemu-system-x86_64 \
    -machine q35 -accel tcg -cpu "${QEMU_CPU:-max}" -smp "$SMP" -m "$MEM" \
    -display none -monitor none -serial stdio -no-reboot -nic none \
    -device isa-debug-exit,iobase=0xf4,iosize=4 \
    -device ich9-ahci,id=ahci0 \
    -drive "id=sd0,file=$DISK_IMG,format=raw,if=none" \
    -device ide-hd,drive=sd0,bus=ahci0.0 \
    -kernel "$KBIN" -initrd "$INITRD" \
    -append "console=ttyS0 silex-pivot pivotroot=/dev/sda init=/init" \
    > "$LOG" 2>&1 || rc=$?
echo "QEMU_RC=$rc"
cat "$LOG"

grep -q 'ahci' "$LOG" || { echo "FAIL: ahci driver did not report anything" >&2; exit 1; }
grep -q 'ahci.*sda' "$LOG" || { echo "FAIL: ahci port did not register sda" >&2; exit 1; }
grep -q 'pivot mount ok' "$LOG" || { echo "FAIL: ext4 mount by init failed" >&2; exit 1; }
grep -q 'pivot ok' "$LOG" || { echo "FAIL: pivot_root failed" >&2; exit 1; }
grep -q 'pivot exec' "$LOG" || { echo "FAIL: exec from new root missing" >&2; exit 1; }
grep -q 'dashell 0.1.0' "$LOG" || { echo "FAIL: dashell binary did not run from ext4 root" >&2; exit 1; }
grep -qE '^7\.3\.6-ferrite[[:space:]]*$' "$LOG" || { echo "FAIL: uname -r from disk root" >&2; exit 1; }
grep -q 'AHCI_DMESG_RC=0' "$LOG" || { echo "FAIL: dmesg from disk root" >&2; exit 1; }
grep -q 'AHCI_APIS_OK' "$LOG" || { echo "FAIL: apis echo from disk root" >&2; exit 1; }
grep -q 'AHCI_EXT4_ROOT_OK=1' "$LOG" || { echo "FAIL: apis cat from disk root" >&2; exit 1; }
grep -q '1 /etc/hostname' "$LOG" || { echo "FAIL: apis wc from disk root" >&2; exit 1; }
grep -q 'f1' "$LOG" || { echo "FAIL: apis ls from disk root" >&2; exit 1; }
[ "$(grep -c 'AHCI_EXT4_ROOT_OK=1' "$LOG")" -ge 2 ] || { echo "FAIL: apis cp+cat from disk root" >&2; exit 1; }
grep -q 'ENOENT' "$LOG" || { echo "FAIL: apis rm left files behind" >&2; exit 1; }
echo "PASS: pivot_root into ext4 SATA rootfs via AHCI, dashell and apis served from disk"
