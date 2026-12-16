#!/bin/bash
# Boot Silex with aetheris as /init under QEMU. Usage: silex-boot.sh [--test|--shell]
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
mode=${1:---test}
case "$mode" in
    --test|--shell) ;;
    *) echo "Usage: $0 [--test|--shell]" >&2; exit 2 ;;
esac
if [[ -z ${FERRITE:-} ]]; then
    cargo build --release
    FERRITE=target/x86_64-unknown-none/release/ferrite
fi
(cd userland/aetheris && cargo build --release)
AETHERIS=userland/aetheris/target/x86_64-unknown-none/release/aetheris
mkdir -p build
vm=$(mktemp -d build/silex-boot.XXXXXXXX)
trap 'rm -rf -- "$vm"' EXIT
mkdir -p "$vm/root"/{bin,dev,proc,sys,tmp}
cp "$AETHERIS" "$vm/root/init"
chmod 755 "$vm/root/init"
if [[ $mode = --shell ]]; then
    cp "$(command -v busybox)" "$vm/root/bin/busybox"
    ln -s busybox "$vm/root/bin/sh"
fi
(cd "$vm/root"; find . | sort | cpio -o -H newc -R 0:0 --quiet) > "$vm/root.cpio"
args=(-machine q35 -accel tcg -cpu max -smp "${SMP:-2}" -m "${MEM:-1G}" -vga std
      -display none -monitor none -serial stdio -no-reboot -nic none
      -device isa-debug-exit,iobase=0xf4,iosize=4 -kernel "$FERRITE" -initrd "$vm/root.cpio")
rc=0
if [[ $mode = --test ]]; then
    timeout -k 2 "${TIMEOUT:-90}" qemu-system-x86_64 "${args[@]}" -append 'console=ttyS0 silex-test strace' \
        </dev/null > "$vm/serial.log" 2>&1 || rc=$?
    cat "$vm/serial.log"
    grep -q 'mount proc ok' "$vm/serial.log"
    grep -q 'mount sysfs ok' "$vm/serial.log"
    grep -q 'mount devtmpfs ok' "$vm/serial.log"
    grep -q 'signal ok' "$vm/serial.log"
    grep -q 'readdir' "$vm/serial.log"
    grep -q 'init child ok' "$vm/serial.log"
    grep -q 'init ok' "$vm/serial.log"
    grep -q 'init exited with status 0x0' "$vm/serial.log"
else
    qemu-system-x86_64 "${args[@]}" -append 'console=ttyS0' || rc=$?
fi
[[ $rc = 0 || $rc = 1 ]] || exit "$rc"
