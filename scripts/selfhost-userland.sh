#!/bin/bash
# Self-hosting the Silex userland: pack rustc + cargo + rust-lld + the
# userland sources into an initramfs, boot ferrite, compile kurogane, dashell
# and apis with cargo --offline INSIDE ferrite, then smoke the built binaries
# in the guest. Trimmed from selfhost.sh: no linux-gnu std (we only build for
# x86_64-unknown-none) and no kernel rebuild, so it fits in ~2 GiB of TCG RAM.
set -euo pipefail
cd "$(dirname "$0")/.."
R="$PWD"

SMP=${SMP:-2}
MEM=${MEM:-2048}
TIMEOUT=${TIMEOUT:-1800}
REBUILD_RD=${REBUILD_RD:-0}
TC=${TC:-$(rustc +nightly-2026-10-11 --print sysroot 2>/dev/null || echo "${RUSTUP_HOME:-$HOME/.rustup}/toolchains/nightly-2026-10-11-x86_64-unknown-linux-gnu")}
HOSTBIN="${HOSTBIN:-/home/z/my-project/.toolchain/host-tools/bin}"
BUSYBOX="${BUSYBOX:-$(command -v busybox || echo "$HOSTBIN/busybox")}"
[ -x "$BUSYBOX" ] || { echo "[selfhost-ul] busybox not found" >&2; exit 1; }

# first existing path of a host shared library
find_lib() {
    for d in /lib64 /lib/x86_64-linux-gnu /usr/lib/x86_64-linux-gnu /usr/lib /lib; do
        [ -e "$d/$1" ] && { echo "$d/$1"; return 0; }
    done
    return 1
}

cargo build -q --release
KBIN=target/x86_64-unknown-none/release/ferrite

mkdir -p build/selfhost-userland
if [ ! -f build/selfhost-userland/initramfs.cpio ] || [ "$REBUILD_RD" = 1 ]; then
    echo "[selfhost-ul] staging rootfs..."
    ROOT=$(mktemp -d /tmp/silex-selfhost-ul.XXXXXX)
    trap 'rm -rf "$ROOT"' EXIT

    mkdir -p "$ROOT"/bin "$ROOT"/usr/bin "$ROOT"/usr/lib "$ROOT"/lib64 \
             "$ROOT"/proc "$ROOT"/sys "$ROOT"/tmp "$ROOT"/dev "$ROOT"/root \
             "$ROOT"/rust/bin "$ROOT"/rust/lib/rustlib/x86_64-unknown-linux-gnu/bin/gcc-ld \
             "$ROOT"/rust/lib/rustlib/x86_64-unknown-none/lib "$ROOT"/src

    # Busybox coreutils
    cp "$BUSYBOX" "$ROOT"/bin/busybox
    for a in sh ash ls cat cp mv rm mkdir rmdir ln chmod dirname basename head tail grep sed awk sort uniq wc env true false echo printf uname nproc date sha256sum readlink stat touch find xargs poweroff mount umount sleep; do
        ln -s busybox "$ROOT"/bin/$a
    done
    ln -s /bin/sh "$ROOT"/usr/bin/env 2>/dev/null || true

    # System shared libraries + dynamic linker: rustc and cargo are glibc
    # binaries, the kernel loads them natively (PT_INTERP path).
    LD=$(find_lib ld-linux-x86-64.so.2) || { echo "no ld-linux found" >&2; exit 1; }
    # -L: /lib64/ld-linux is usually a symlink; the guest needs the real file
    cp -L "$LD" "$ROOT"/lib64/ld-linux-x86-64.so.2
    for lib in libc.so.6 libm.so.6 libdl.so.2 librt.so.1 libpthread.so.0 libgcc_s.so.1 libz.so.1; do
        L=$(find_lib "$lib") && cp -L "$L" "$ROOT/usr/lib/$lib" || echo "[selfhost-ul] skipping $lib"
    done

    # Rust nightly toolchain: compiler + cargo + lld, host std omitted.
    cp "$TC/bin/rustc" "$TC/bin/cargo" "$ROOT/rust/bin/"
    cp -a "$TC/lib"/librustc_driver-*.so "$TC/lib"/libLLVM* "$ROOT/rust/lib/"
    cp -a "$TC/lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld" "$ROOT/rust/lib/rustlib/x86_64-unknown-linux-gnu/bin/"
    cp -a "$TC/lib/rustlib/x86_64-unknown-linux-gnu/bin/gcc-ld"/* "$ROOT/rust/lib/rustlib/x86_64-unknown-linux-gnu/bin/gcc-ld/"
    cp -a "$TC/lib/rustlib/x86_64-unknown-none/lib"/* "$ROOT/rust/lib/rustlib/x86_64-unknown-none/lib/"
    ln -s /rust/bin/rustc "$ROOT/usr/bin/rustc"
    ln -s /rust/bin/cargo "$ROOT/usr/bin/cargo"

    # Userland sources (kurogane path deps only: no vendoring needed)
    cp -a userland "$ROOT/src/userland"
    rm -rf "$ROOT"/src/userland/*/target
    mkdir -p "$ROOT/src/.cargo"
    cp .cargo/config.toml "$ROOT/src/.cargo/config.toml"

    cat > "$ROOT/init" <<'EOF'
#!/bin/sh
export PATH=/rust/bin:/usr/bin:/bin
export HOME=/root
export TMPDIR=/tmp
export RUSTC=/rust/bin/rustc
export CARGO_HOME=/tmp/cargo-home
mount -t devtmpfs devtmpfs /dev 2>/dev/null || true
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mkdir -p /tmp/cargo-home

echo "=== SELFHOST USERLAND ENV ==="
uname -r
rustc --version
cargo --version

echo "=== BUILD kurogane inside ferrite ==="
cd /src/userland/kurogane
t0=$(date +%s)
cargo build --offline -j 2
krc=$?
echo "kurogane_cargo_rc=$krc elapsed=$(( $(date +%s) - t0 ))s"

echo "=== BUILD dashell inside ferrite ==="
cd /src/userland/dashell
cargo build --offline -j 2
drc=$?
echo "dashell_cargo_rc=$drc"

echo "=== BUILD apis inside ferrite ==="
cd /src/userland/apis
cargo build --offline -j 2
arc=$?
echo "apis_cargo_rc=$arc"

echo "=== BUILD aetheris inside ferrite ==="
cd /src/userland/aetheris
cargo build --offline -j 2
brc=$?
echo "aetheris_cargo_rc=$brc"

D=/src/userland/dashell/target/x86_64-unknown-none/debug/dashell
U=/src/userland/apis/target/x86_64-unknown-none/debug/apis
A=/src/userland/aetheris/target/x86_64-unknown-none/debug/aetheris
if [ "$krc" = 0 ] && [ "$drc" = 0 ] && [ "$arc" = 0 ] && [ "$brc" = 0 ]; then
    echo "=== SMOKE built binaries inside ferrite ==="
    "$D" -c 'echo SELFHOST_DASHELL_OK' || echo "dashell smoke rc=$?"
    "$U" uname -r
    "$A" --smoke > /tmp/asmoke.out 2>&1 && echo "aetheris smoke rc=0" || echo "aetheris smoke rc=$?"
    grep -q 'smoke ok' /tmp/asmoke.out && echo "SELFHOST_AETHERIS_SMOKE_OK"
    ls -l "$D" "$U" "$A"
else
    echo "build failed, skipping smoke"
fi
echo "SELFHOST_USERLAND_EXIT=$(( krc + drc + arc + brc ))"
poweroff -f
EOF
    chmod +x "$ROOT/init"

    echo "[selfhost-ul] packing cpio..."
    if command -v cpio >/dev/null 2>&1; then
        (cd "$ROOT" && find . | cpio -o -H newc --quiet) > build/selfhost-userland/initramfs.cpio
    else
        (cd "$ROOT" && find . | sort | python3 "$R/scripts/mkcpio.py") > build/selfhost-userland/initramfs.cpio
    fi
    ls -lh build/selfhost-userland/initramfs.cpio
fi

LOG=build/selfhost-userland/serial.log
echo "[selfhost-ul] booting ferrite (SMP=$SMP, MEM=$MEM)..."
timeout -s KILL "$TIMEOUT" qemu-system-x86_64 \
    -machine q35 -accel tcg -cpu "${QEMU_CPU:-max}" -smp "$SMP" -m "$MEM" \
    -display none -monitor none -serial stdio -no-reboot -nic none \
    -device isa-debug-exit,iobase=0xf4,iosize=4 \
    -kernel "$KBIN" -initrd build/selfhost-userland/initramfs.cpio \
    -append "console=ttyS0" </dev/null > "$LOG" 2>&1 || true

fail=0
grep -q 'kurogane_cargo_rc=0' "$LOG" || { echo "FAIL: kurogane cargo build in guest" >&2; fail=1; }
grep -q 'dashell_cargo_rc=0' "$LOG" || { echo "FAIL: dashell cargo build in guest" >&2; fail=1; }
grep -q 'apis_cargo_rc=0' "$LOG" || { echo "FAIL: apis cargo build in guest" >&2; fail=1; }
grep -q 'aetheris_cargo_rc=0' "$LOG" || { echo "FAIL: aetheris cargo build in guest" >&2; fail=1; }
grep -q 'SELFHOST_DASHELL_OK' "$LOG" || { echo "FAIL: built dashell smoke" >&2; fail=1; }
grep -qF '7.3.6-ferrite' "$LOG" || { echo "FAIL: built apis uname -r" >&2; fail=1; }
grep -q 'SELFHOST_AETHERIS_SMOKE_OK' "$LOG" || { echo "FAIL: built aetheris smoke" >&2; fail=1; }
grep -q 'SELFHOST_USERLAND_EXIT=0' "$LOG" || { echo "FAIL: selfhost userland exit" >&2; fail=1; }

tail -40 "$LOG"
if [ "$fail" = 0 ]; then echo "SELFHOST USERLAND OK"; else echo "SELFHOST USERLAND FAILED"; exit 1; fi
