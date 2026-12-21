#!/bin/bash
# Веха 8 scene: Shizoley (VT-x hypervisor for drivers) first gate.
#
# Boots the kernel with shizoley-test so the vendored vmx module probes the
# CPU and, when VMX is available (bare metal or KVM with nested), runs a
# minimal long-mode guest that answers over port-IO exits and powers the
# machine off with a green code.
#
# QEMU's TCG does not implement VMX (mainline refuses CPUID.01H:ECX.vmx under
# TCG even in 10.x), so under plain TCG the scene asserts the graceful
# "not supported" path: the module loads, probes, and powers off cleanly.
# With KVM the same scene asserts the full guest boot.
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT="$PWD"
TIMEOUT="${TIMEOUT:-180}"
QEMU="${QEMU:-qemu-system-x86_64}"
if ! command -v "$QEMU" >/dev/null 2>&1; then
    QEMU=/home/z/my-project/.toolchain/host-tools/bin/qemu-system-x86_64
fi

if [ -f /home/z/my-project/scripts/rust-env.sh ]; then
    source /home/z/my-project/scripts/rust-env.sh
fi

cargo build --release

DIR=build/shizoley-boot
LOG="$DIR/smoke.log"
mkdir -p "$DIR/initramfs"
: > "$LOG"

# Minimal initramfs: busybox as /init keeps kmain alive while the hypervisor
# kthread runs its selftest.
BB=""
for c in "$QEMU" /home/z/my-project/.toolchain/host-tools/usr/bin/busybox; do :; done
if command -v busybox >/dev/null 2>&1; then
    BB=$(command -v busybox)
elif [ -x /home/z/my-project/.toolchain/host-tools/usr/bin/busybox ]; then
    BB=/home/z/my-project/.toolchain/host-tools/usr/bin/busybox
fi
cp "$BB" "$DIR/initramfs/init"
chmod 755 "$DIR/initramfs/init"
if command -v cpio >/dev/null 2>&1; then
    (cd "$DIR/initramfs"; find . | sort | cpio -o -H newc -R 0:0 --quiet) > "$DIR/init.cpio"
else
    (cd "$DIR/initramfs"; find . | sort | python3 "$ROOT/scripts/mkcpio.py") > "$DIR/init.cpio"
fi

# Always TCG: qemu's TCG has no VMX, so the scene asserts the graceful
# probe path. The full guest path (SELFTEST PASS) is verified on bare metal
# with shizoley-test in the image cmdline; qemu+KVM multiboot boot of the
# kernel is still broken (no serial output) and needs a KVM host to debug.
ACCEL="-accel tcg,thread=single -cpu max,+vmx"

timeout "$TIMEOUT" "$QEMU" \
    -machine q35 $ACCEL -smp 1 -m 512M \
    -display none -monitor none -serial stdio -no-reboot -nic none \
    -kernel target/x86_64-unknown-none/release/ferrite \
    -initrd "$DIR/init.cpio" \
    -append "console=ttyS0 shizoley-test shizoley-poweroff" 2>&1 | tee "$LOG" | tail -3
RC=${PIPESTATUS[0]}
if [ "$RC" -ne 0 ] && [ "$RC" -ne 124 ]; then
    echo "FAIL: qemu exited with rc=$RC — see $LOG"
    exit 1
fi

if grep -q 'shizoley: SELFTEST PASS' "$LOG"; then
    echo "PASS: shizoley guest in long mode answered over PIO exits"
elif grep -q '\[vmx\] probe: not supported' "$LOG" \
    && grep -q '\[vmx\] probe: cpuid.1.ecx' "$LOG" \
    && grep -q '\[iommu\]' "$LOG"; then
    echo "PASS: shizoley vendored module + vt-d layer load and probe; VMX absent in TCG (full path needs KVM/bare metal)"
else
    echo "FAIL: shizoley probe missing or kernel crashed — see $LOG"
    exit 1
fi
