#!/bin/sh
# pivot_root smoke: boot with aetheris in initramfs, mount ext4 NVMe rootfs,
# pivot_root into it and exec /init from the disk (no kernel root= swap).
# Boot is TCG-only so it runs everywhere (CI included).
set -e
cd "$(dirname "$0")/.."

SMP=${SMP:-2}
MEM=${MEM:-1G}
PROFILE=${PROFILE:-release}
TIMEOUT=${TIMEOUT:-240}
DIR=build/pivot-root
mkdir -p "$DIR"

if [ "$PROFILE" = release ]; then
    cargo build -q --release
    KBIN=target/x86_64-unknown-none/release/ferrite
else
    cargo build -q
    KBIN=target/x86_64-unknown-none/debug/ferrite
fi

BB=$(command -v busybox || true)
[ -n "$BB" ] || { echo "busybox not found on host" >&2; exit 2; }
DASHELL=userland/dashell/target/x86_64-unknown-none/release/dashell

(cd userland/aetheris && cargo build --release)
(cd userland/dashell && cargo build --release)
AETHERIS=userland/aetheris/target/x86_64-unknown-none/release/aetheris

WORK=$(mktemp -d /tmp/ferrite-pivot.XXXXXX)
trap 'rm -rf "$WORK"' EXIT

# 1. whole-disk ext4 rootfs image seeded from a host directory
ROOT_SRC="$WORK/rootfs"
mkdir -p "$ROOT_SRC/bin" "$ROOT_SRC/dev" "$ROOT_SRC/proc" "$ROOT_SRC/sys" "$ROOT_SRC/old"
cp "$BB" "$ROOT_SRC/bin/busybox"
chmod 755 "$ROOT_SRC/bin/busybox"
for a in sh cat mount poweroff echo ls grep; do
    ln -s busybox "$ROOT_SRC/bin/$a"
done
printf 'PIVOT_EXT4_ROOT_OK=1\n' > "$ROOT_SRC/rootfs.marker"
cp "$DASHELL" "$ROOT_SRC/init2"
chmod 755 "$ROOT_SRC/init2"

cat > "$ROOT_SRC/init" <<'EOF'
#!/bin/sh
export PATH=/bin
echo "NEW_ROOT_PWD=$(pwd)"
echo "M_PATH=$PATH"
/bin/busybox mount -t proc proc /proc && echo M2_OK || echo M2_FAIL
/bin/busybox ls -l /bin
echo M3_SYMLINK_EXEC
/bin/mount -t proc proc /proc && echo M3_OK || echo M3_FAIL
echo M4_PATH_EXEC
mount -t proc proc /proc && echo M4_OK || echo M4_FAIL
/bin/busybox cat /rootfs.marker
/bin/busybox poweroff -f
EOF
chmod 755 "$ROOT_SRC/init"

DISK_IMG="$DIR/pivot-disk.img"
truncate -s 96M "$DISK_IMG"
mkfs.ext4 -q -F -O ^has_journal,^metadata_csum -d "$ROOT_SRC" "$DISK_IMG"

# 2. initramfs with aetheris only
INITRD="$DIR/pivot.cpio"
mkdir -p "$WORK/cpio"
cp "$AETHERIS" "$WORK/cpio/init"
chmod 755 "$WORK/cpio/init"
(cd "$WORK/cpio"; find . | sort | cpio -o -H newc -R 0:0 --quiet) > "$INITRD"

# 3. boot under TCG with initramfs + NVMe disk
LOG="$DIR/pivot.log"
rm -f "$LOG"
( i=0; while [ $i -lt 150 ] && ! grep -q 'pivot exec' "$LOG" 2>/dev/null; do sleep 2; i=$((i+1)); done; printf 'version\necho ROOT_LISTING: /*\necho BIN_LISTING: /bin/*\necho BIN_CD:; cd /bin; echo *\nexit\n' ) | timeout -s KILL "$TIMEOUT" qemu-system-x86_64 \
    -machine q35 -accel tcg -cpu max -smp "$SMP" -m "$MEM" \
    -display none -monitor none -serial stdio -no-reboot -nic none \
    -device isa-debug-exit,iobase=0xf4,iosize=4 \
    -drive "id=nv0,file=$DISK_IMG,format=raw,if=none" \
    -device nvme,drive=nv0,serial=ferritepiv \
    -kernel "$KBIN" -initrd "$INITRD" \
    -append "console=ttyS0 silex-pivot pivotroot=/dev/nvme0n1 init=/init nvme.rw=SERIAL=ferritepiv" \
    </dev/null > "$LOG" 2>&1 || rc=$?
echo "QEMU_RC=$rc"
cat "$LOG"

grep -q 'pivot mount ok' "$LOG" || { echo "FAIL: ext4 mount by init failed" >&2; exit 1; }
grep -q 'pivot ok' "$LOG" || { echo "FAIL: pivot_root failed" >&2; exit 1; }
grep -q 'pivot exec' "$LOG" || { echo "FAIL: exec from new root missing" >&2; exit 1; }
grep -q 'dashell 0.1.0' "$LOG" || { echo "FAIL: dashell binary did not run from ext4 root" >&2; exit 1; }
echo "PASS: pivot_root into ext4 NVMe rootfs, /init executed from disk"
