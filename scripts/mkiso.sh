#!/bin/bash
# Build silex.iso: UEFI-bootable ISO9660 (El Torito EFI entry + plain ISO
# fallback) that boots the Silex kernel with a busybox initramfs carrying the
# guest Linux bzImage + amdgpu initrd. On hardware with VMX the kernel runs
# the shizoley selftest and then starts the guest Linux against the AMD card.
set -euo pipefail
cd "$(dirname "$0")/.."
R="$PWD"

KERNEL="${KERNEL:-target/x86_64-unknown-none/release/ferrite}"
LOADER="${LOADER:-loader/target/x86_64-unknown-uefi/release/ferrite-loader.efi}"
OUT="${OUT:-silex.iso}"
WORK="${WORK:-$(mktemp -d /tmp/silex-iso.XXXXXX)}"
HOSTBIN="${HOSTBIN:-/home/z/my-project/.toolchain/host-tools/bin}"
export LD_LIBRARY_PATH="${LD_LIBRARY_PATH:+$LD_LIBRARY_PATH:}$HOSTBIN/../usr/lib/x86_64-linux-gnu:$HOSTBIN/../lib/x86_64-linux-gnu"
MCOPY="${MCOPY:-$(command -v mcopy || echo "$HOSTBIN/mcopy")}"
MKFAT="${MKFAT:-$(command -v mkfs.vfat || echo "$HOSTBIN/mkfs.vfat")}"
MMD="${MMD:-$(command -v mmd || echo "$HOSTBIN/mmd")}"
BB=""
if command -v busybox >/dev/null 2>&1; then BB=$(command -v busybox)
elif [ -x /home/z/my-project/.toolchain/host-tools/usr/bin/busybox ]; then BB=/home/z/my-project/.toolchain/host-tools/usr/bin/busybox
elif [ -x "$R/build/guest-cache/root/bin/busybox" ]; then BB="$R/build/guest-cache/root/bin/busybox"
else echo "busybox not found" >&2; exit 1; fi

[ -x "$KERNEL" ] || { source /home/z/my-project/scripts/rust-env.sh 2>/dev/null || true; cargo build -q --release --offline; }
[ -f "$LOADER" ] || (cd loader && cargo build -q --release --offline)

# 1. initramfs: busybox + guest kernel/initrd for the shizoley guest boot
GUEST_BZ="${GUEST_BZ:-build/guest/bzImage}"
GUEST_INITRD="${GUEST_INITRD:-build/guest/initrd.img}"
mkdir -p "$WORK/initramfs" "$WORK/initramfs/bin"
cat > "$WORK/initramfs/init" << 'INITEOF'
#!/bin/sh
export PATH=/bin:/usr/bin
mount -t proc proc /proc 2>/dev/null
mount -t sysfs sysfs /sys 2>/dev/null
mount -t devtmpfs devtmpfs /dev 2>/dev/null || true
echo
echo "silex live system ready (ISO boot)"
# keep a shell on the serial console for the operator
setsid sh -c 'exec sh </dev/ttyS0 >/dev/ttyS0 2>&1' &
while :; do sleep 3600; done
INITEOF
chmod +x "$WORK/initramfs/init"
cp "$BB" "$WORK/initramfs/bin/busybox"
for applet in sh cat ls grep dmesg sleep echo uname mount ps; do ln -sf busybox "$WORK/initramfs/bin/$applet"; done
[ -f "$GUEST_BZ" ] && cp "$GUEST_BZ" "$WORK/initramfs/bzImage"
[ -f "$GUEST_INITRD" ] && cp "$GUEST_INITRD" "$WORK/initramfs/initrd.img"
python3 scripts/makecpio.py "$WORK/initramfs" "$WORK/initramfs.cpio.gz"

# 2. staging tree (uppercase dir names keep the ISO9660 writer simple)
mkdir -p "$WORK/iso/EFI/BOOT" "$WORK/iso/EFI/FERRITE" "$WORK/iso/BOOT"
cp "$LOADER" "$WORK/iso/EFI/BOOT/BOOTX64.EFI"
cp "$KERNEL" "$WORK/iso/EFI/FERRITE/ferrite"
printf 'console=ttyS0 shizoley-test shizoley-guest=/bzImage shizoley-initrd=/initrd.img\n' > "$WORK/iso/EFI/FERRITE/cmdline.txt"
cp "$WORK/initramfs.cpio.gz" "$WORK/iso/EFI/FERRITE/initramfs.cpio.gz"

# 3. El Torito boot image: tiny FAT with the same loader
rm -f "$WORK/efiboot.img"
"$MKFAT" -C "$WORK/efiboot.img" 1024
"$MMD" -i "$WORK/efiboot.img" ::/EFI ::/EFI/BOOT
"$MCOPY" -i "$WORK/efiboot.img" "$LOADER" ::/EFI/BOOT/BOOTX64.EFI
cp "$WORK/efiboot.img" "$WORK/iso/BOOT/efiboot.img"

# 4. assemble the ISO
python3 scripts/makeiso.py "$WORK/iso" "$WORK/efiboot.img" "$OUT" SILEX
echo "work dir: $WORK"
