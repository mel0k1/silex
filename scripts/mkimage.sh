#!/bin/bash
# Build silex.img: GPT disk with an ESP (UEFI loader, kernel, cmdline) and an
# ext4 root partition with the Silex userland. No root needed: filesystems are
# built as separate files and dd'ed into the partition slots.
set -euo pipefail
cd "$(dirname "$0")/.."
R="$PWD"

KERNEL="${KERNEL:-target/x86_64-unknown-none/release/ferrite}"
LOADER="${LOADER:-loader/target/x86_64-unknown-uefi/release/ferrite-loader.efi}"
APIS="${APIS:-userland/apis/target/x86_64-unknown-none/release/apis}"
DASHELL="${DASHELL:-userland/dashell/target/x86_64-unknown-none/release/dashell}"
AETHERIS="${AETHERIS:-userland/aetheris/target/x86_64-unknown-none/release/aetheris}"
OUT="${OUT:-silex.img}"
WORK="${WORK:-$(mktemp -d /tmp/silex-img.XXXXXX)}"
mkdir -p "$WORK"
HOSTBIN="${HOSTBIN:-/home/z/my-project/.toolchain/host-tools/bin}"
export LD_LIBRARY_PATH="${LD_LIBRARY_PATH:+$LD_LIBRARY_PATH:}$HOSTBIN/../usr/lib/x86_64-linux-gnu:$HOSTBIN/../lib/x86_64-linux-gnu"
# prefer system tools (CI runner), fall back to the sandbox toolchain
SFDISK="${SFDISK:-$(command -v sfdisk || echo "$HOSTBIN/sfdisk")}"
MKFAT="${MKFAT:-$(command -v mkfs.vfat || echo "$HOSTBIN/mkfs.vfat")}"
MCOPY="${MCOPY:-$(command -v mcopy || echo "$HOSTBIN/mcopy")}"
MMD="${MMD:-$(command -v mmd || echo "$HOSTBIN/mmd")}"
MKE2FS="${MKE2FS:-$(command -v mke2fs || echo "$HOSTBIN/mke2fs")}"

[ -x "$KERNEL" ] || cargo build -q --release
[ -f "$LOADER" ] || (cd loader && cargo build -q --release)
[ -x "$APIS" ] || (cd userland/apis && cargo build -q --release)
[ -x "$DASHELL" ] || (cd userland/dashell && cargo build -q --release)
[ -x "$AETHERIS" ] || (cd userland/aetheris && cargo build -q --release)

command -v mcopy >/dev/null 2>&1 || true

# partition geometry (512-byte sectors)
ESP_START=2048
ESP_SECTORS=131072     # 64 MiB: keeps the FAT32 cluster count above the 65525 minimum
ROOT_START=$((ESP_START + ESP_SECTORS))
ROOT_SECTORS=196608    # 96 MiB: holds the userland plus the shizoley guest images

# 1. GPT layout
IMG="$WORK/silex.img"
truncate -s 224M "$IMG"
# stable partition GUIDs so root=PARTUUID=... survives real-hardware device
# renaming (a USB stick is sda, an internal disk is nvme0n1, ...)
ESP_UUID="a1b2c3d4-5e6f-4a7b-8c9d-0e1f2a3b4c5d"
ROOT_UUID="7e11d47a-6b3c-4f8e-9a2d-15c0ffeeba55"
"$SFDISK" -q "$IMG" <<EOF
label: gpt
unit: sectors
first-lba: 2048
start=$ESP_START, size=$ESP_SECTORS, type=uefi, uuid=$ESP_UUID
start=$ROOT_START, size=$ROOT_SECTORS, type=linux, uuid=$ROOT_UUID
EOF

# 2. ESP: loader at the removable-media fallback path, kernel + cmdline
ESP="$WORK/esp.img"
truncate -s $((ESP_SECTORS * 512)) "$ESP"
"$MKFAT" -F 32 -s 1 -n SILEX "$ESP" >/dev/null
"$MMD" -i "$ESP" ::/EFI ::/EFI/BOOT ::/EFI/ferrite
"$MCOPY" -i "$ESP" "$LOADER" ::/EFI/BOOT/BOOTX64.EFI
"$MCOPY" -i "$ESP" "$KERNEL" ::/EFI/ferrite/ferrite
GUEST_ARGS=""
if [ -f "$R/build/guest/bzImage" ] && [ -f "$R/build/guest/initrd.img" ]; then
    GUEST_ARGS="shizoley-guest=/boot/guest/bzImage shizoley-initrd=/boot/guest/initrd.img"
fi
printf 'root=PARTUUID=%s init=/bin/aetheris console=ttyS0 shizoley-test %s%s%s\n' "$ROOT_UUID" "$GUEST_ARGS" "${RW_GRANT:+ nvme.rw=PARTUUID=$ROOT_UUID}" "${EXTRA_CMDLINE:+ $EXTRA_CMDLINE}" > "$WORK/cmdline.txt"
"$MCOPY" -i "$ESP" "$WORK/cmdline.txt" ::/EFI/ferrite/cmdline.txt

# 3. ext4 root seeded from a host directory (same set the pivot smoke runs)
ROOT_SRC="$WORK/rootfs"
mkdir -p "$ROOT_SRC/bin" "$ROOT_SRC/dev" "$ROOT_SRC/proc" "$ROOT_SRC/sys" "$ROOT_SRC/etc"
cp "$DASHELL" "$ROOT_SRC/bin/init2"
cp "$DASHELL" "$ROOT_SRC/bin/dashell"
cp "$APIS" "$ROOT_SRC/bin/apis"
cp "$AETHERIS" "$ROOT_SRC/bin/aetheris"
chmod 755 "$ROOT_SRC/bin/init2" "$ROOT_SRC/bin/dashell" "$ROOT_SRC/bin/apis" "$ROOT_SRC/bin/aetheris"
ln -s dashell "$ROOT_SRC/bin/sh"
for a in cat ls ps pidof netcat wget poweroff reboot echo env cp free grep head mkdir mv rm sync tail touch uptime wc true false ln chmod date sleep sort uniq df du find xargs kill uname dmesg; do
    ln -s apis "$ROOT_SRC/bin/$a"
done
printf 'silex\n' > "$ROOT_SRC/etc/hostname"
# shizoley guest linux images (built by scripts/mkguest-initramfs.sh)
if [ -f "$R/build/guest/bzImage" ] && [ -f "$R/build/guest/initrd.img" ]; then
    mkdir -p "$ROOT_SRC/boot/guest"
    cp "$R/build/guest/bzImage" "$ROOT_SRC/boot/guest/bzImage"
    cp "$R/build/guest/initrd.img" "$ROOT_SRC/boot/guest/initrd.img"
fi
# init services: the shell comes from the config, aetheris knows nothing
# about specific services; greeter/fastfail exercise the respawn throttle.
cat > "$ROOT_SRC/etc/init.conf" <<'EOF'
# silex init services: name: /path args...
console: /bin/sh -i
greeter: /bin/apis echo AETHERIS_GREETER_OK
fastfail: /bin/apis true
EOF
ROOT="$WORK/root.img"
truncate -s $((ROOT_SECTORS * 512)) "$ROOT"
"$MKE2FS" -q -F -O extents,^has_journal,^metadata_csum -d "$ROOT_SRC" "$ROOT"

# 4. assemble
dd if="$ESP" of="$IMG" bs=512 seek=$ESP_START conv=notrunc status=none
dd if="$ROOT" of="$IMG" bs=512 seek=$ROOT_START conv=notrunc status=none

# validate: GPT still sane after dd (dosfstools/mke2fs never touch the table)
"$SFDISK" -l "$IMG" >/dev/null

if [ "$OUT" != /dev/null ]; then
    cp "$IMG" "$OUT"
    echo "silex.img: $OUT ($(( ($(stat -c %s "$OUT") + 1048575) / 1048576 )) MiB, ESP $((ESP_SECTORS * 512 / 1048576))M + root $((ROOT_SECTORS * 512 / 1048576))M)"
fi
echo "work dir: $WORK"
