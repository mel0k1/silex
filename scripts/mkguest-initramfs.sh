#!/bin/bash
# Build the guest Linux initramfs for the Shizoley amdgpu passthrough demo:
# Alpine minirootfs + the linux-lts bzImage + amdgpu modules and firmware.
# Output: build/guest/bzImage (guest kernel) and build/guest/initrd.img
# (gzipped newc cpio). The guest /init probes amdgpu and drops to a shell on
# ttyS0; without an AMD card it still boots and says so gracefully.
set -euo pipefail
cd "$(dirname "$0")/.."
R="$PWD"

MIRROR="https://dl-cdn.alpinelinux.org/alpine/latest-stable"
ARCH="x86_64"
CACHE="build/guest-cache"
OUT="build/guest"
ROOT="$CACHE/root"
mkdir -p "$CACHE" "$OUT"

HOSTBIN="${HOSTBIN:-/home/z/my-project/.toolchain/host-tools/bin}"
CPIO="${CPIO:-$(command -v cpio || echo "$HOSTBIN/cpio")}"
DEPMOD="${DEPMOD:-$(command -v depmod || true)}"
[ -x "$CPIO" ] || CPIO="$CACHE/busybox-cpio" # set below after rootfs extract

echo "==> resolving package versions"
curl -s -m 60 "$MIRROR/main/$ARCH/APKINDEX.tar.gz" -o "$CACHE/APKINDEX.tgz"
tar -xzf "$CACHE/APKINDEX.tgz" -C "$CACHE" APKINDEX 2>/dev/null || tar -xzf "$CACHE/APKINDEX.tgz" -C "$CACHE"
LTS=$(grep -A2 '^P:linux-lts$' "$CACHE/APKINDEX" | grep '^V:' | head -1 | cut -d: -f2)
FW=$(grep -A2 '^P:linux-firmware-amdgpu$' "$CACHE/APKINDEX" | grep '^V:' | head -1 | cut -d: -f2)
[ -n "$LTS" ] && [ -n "$FW" ] || { echo "cannot resolve package versions" >&2; exit 1; }
echo "    linux-lts $LTS, linux-firmware-amdgpu $FW"

dl() { # url out
    [ -s "$2" ] && { echo "    cached $(basename "$2")"; return; }
    echo "    downloading $(basename "$2")"
    curl -sS -L -m 900 -o "$2" "$1"
}
MINI=$(curl -s -m 60 "$MIRROR/releases/$ARCH/" | grep -o 'alpine-minirootfs-[^"]*x86_64.tar.gz' | tail -1)
[ -n "$MINI" ] || { echo "no minirootfs found" >&2; exit 1; }
dl "$MIRROR/releases/$ARCH/$MINI" "$CACHE/$MINI"
dl "$MIRROR/main/$ARCH/linux-lts-$LTS.apk" "$CACHE/linux-lts-$LTS.apk"
dl "$MIRROR/main/$ARCH/linux-firmware-amdgpu-$FW.apk" "$CACHE/linux-firmware-amdgpu-$FW.apk"

echo "==> unpacking"
rm -rf "$ROOT"
mkdir -p "$ROOT"
tar -xzf "$CACHE/$MINI" -C "$ROOT"
mkdir -p "$CACHE/lts" "$CACHE/fw"
tar -xzf "$CACHE/linux-lts-$LTS.apk" -C "$CACHE/lts"
tar -xzf "$CACHE/linux-firmware-amdgpu-$FW.apk" -C "$CACHE/fw"

KVER=$(ls "$CACHE/lts/lib/modules" 2>/dev/null | head -1)
[ -n "$KVER" ] || { echo "no kernel modules in linux-lts apk" >&2; exit 1; }
echo "    guest kernel $KVER"

echo "==> assembling initramfs"
mkdir -p "$ROOT/lib/modules" "$ROOT/lib/firmware" "$ROOT/proc" "$ROOT/sys" "$ROOT/dev" "$ROOT/run" "$ROOT/tmp" "$ROOT/etc"
cp "$CACHE/lts/boot/vmlinuz-lts" "$OUT/bzImage"
cp -a "$CACHE/lts/lib/modules/$KVER" "$ROOT/lib/modules/"
rm -f "$ROOT/lib/modules/$KVER/kernel/drivers/gpu/drm/amd/amdgpu"/*.mod 2>/dev/null || true
cp -a "$CACHE/fw/lib/firmware/amdgpu" "$ROOT/lib/firmware/"
# slim the module tree to amdgpu + its dependency closure and emit modules.dep
python3 scripts/gen-modules-dep.py "$ROOT" "$KVER"
cat > "$ROOT/init" << 'EOF'
#!/bin/sh
export PATH=/bin:/sbin:/usr/bin:/usr/sbin
mount -t proc proc /proc 2>/dev/null
mount -t sysfs sysfs /sys 2>/dev/null
mount -t devtmpfs devtmpfs /dev 2>/dev/null || true
echo
echo "=== guest linux ready ==="
uname -a
echo "PCI devices:"
grep -H "" /sys/bus/pci/devices/*/vendor /sys/bus/pci/devices/*/class 2>/dev/null | head -30
echo "probing amdgpu..."
modprobe amdgpu 2>&1 | head -5
if ls /sys/class/drm/ 2>/dev/null | grep -q card; then
    echo "AMDGPU: framebuffer device present:"
    ls /sys/class/drm/ | head -5
    dmesg | grep -i -m 12 -E 'amdgpu|drm' || true
else
    echo "AMDGPU: no card0 — no AMD GPU visible in this guest (graceful)"
fi
echo "guest console on ttyS0, type commands:"
setsid sh -c 'exec sh </dev/ttyS0 >/dev/ttyS0 2>&1' &
# keep the init alive; the guest stays up for the supervisor to poke
while :; do sleep 3600; done
EOF
chmod +x "$ROOT/init"
echo "    packing $OUT/initrd.img"
python3 scripts/makecpio.py "$ROOT" "$OUT/initrd.img"
ls -la "$OUT/bzImage" "$OUT/initrd.img" | awk '{print "    ", $5, $9}'
echo "==> done"
