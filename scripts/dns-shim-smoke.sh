#!/bin/bash
# DNS shim smoke: glibc guest with /etc/ld.so.preload = libsilex-dns.so.
# curl and a direct getaddrinfo() test resolve through the aetheris dnscache
# (127.0.0.1:53); the control run removes the preload so glibc NSS (hosts:
# files only) must fail, proving the shim was the resolver.
# Usage: dns-shim-smoke.sh --test
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(pwd)
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
mode=${1:---test}
case "$mode" in
    --test) ;;
    *) echo "Usage: $0 --test" >&2; exit 2 ;;
esac
if [[ -z ${FERRITE:-} ]]; then
    cargo build --release
    FERRITE=target/x86_64-unknown-none/release/ferrite
fi
(cd userland/aetheris && cargo build --release)
AETHERIS=userland/aetheris/target/x86_64-unknown-none/release/aetheris
(cd userland/dashell && cargo build --release)
DASHELL=userland/dashell/target/x86_64-unknown-none/release/dashell
(cd userland/apis && cargo build --release)
APIS=userland/apis/target/x86_64-unknown-none/release/apis

mkdir -p build
vm=$(mktemp -d build/dns-shim.XXXXXXXX)
vm="$(readlink -f "$vm")"
mkdir -p "$vm/root"/{bin,dev,etc,proc,sys,tmp,usr/bin,usr/lib,etc/ssl/certs}
printf 'silex\n' > "$vm/root/etc/hostname"
cp "$AETHERIS" "$vm/root/init"
chmod 755 "$vm/root/init"
cp "$DASHELL" "$vm/root/bin/sh"
chmod 755 "$vm/root/bin/sh"
cp "$APIS" "$vm/root/bin/apis"
chmod 755 "$vm/root/bin/apis"
for a in cat ls ps pidof echo cp mv rm head grep tail touch mkdir true false; do ln -s apis "$vm/root/bin/$a"; done
# glibc guest runtime (Debian/Ubuntu layout; Arch keeps /usr/lib)
for l in ld-linux-x86-64.so.2 libc.so.6 libm.so.6 libnss_dns.so.2 libnss_files.so.2 libresolv.so.2; do
    for dir in /usr/lib /lib/x86_64-linux-gnu /usr/lib/x86_64-linux-gnu /lib64; do
        if [ -e "$dir/$l" ]; then cp -L "$dir/$l" "$vm/root/usr/lib/"; break; fi
    done
done
ln -s usr/lib "$vm/root/lib64"
ln -s usr/lib "$vm/root/lib"
curlbin=$(command -v curl)
cp -L "$curlbin" "$vm/root/bin/curl"
chmod 755 "$vm/root/bin/curl"
ldd "$curlbin" | awk '/=> \//{print $3}' | while read -r lib; do
    [ -e "$vm/root/usr/lib/$(basename "$lib")" ] || cp -L "$lib" "$vm/root/usr/lib/"
done
gcc -shared -fPIC -O2 -Wall -o "$vm/root/usr/lib/libsilex-dns.so" libc/getaddrinfo.c
gcc -O2 -Wall -o "$vm/root/bin/gai-test" libc/gai-test.c
chmod 755 "$vm/root/bin/gai-test"
printf '/usr/lib/libsilex-dns.so\n' > "$vm/root/etc/ld.so.preload"
printf '127.0.0.1 localhost\n::1 localhost\n' > "$vm/root/etc/hosts"
printf 'hosts: files\n' > "$vm/root/etc/nsswitch.conf"
echo "root:x:0:0:root:/root:/bin/sh" > "$vm/root/etc/passwd"
echo "root:x:0:" > "$vm/root/etc/group"

if command -v cpio >/dev/null 2>&1; then
    (cd "$vm/root"; find . | sort | cpio -o -H newc -R 0:0 --quiet) > "$vm/root.cpio"
else
    (cd "$vm/root"; find . | sort | python3 "$root/scripts/mkcpio.py") > "$vm/root.cpio"
fi
rc=0
(
    sleep 30
    printf 'curl -s --max-time 20 http://example.com -o /tmp/a.html\n'
    sleep 10
    printf 'echo CURL1_RC=$?\n'
    sleep 1
    printf 'apis rm /etc/ld.so.preload\n'
    printf 'curl -s --max-time 20 http://example.com -o /tmp/b.html\n'
    sleep 6
    printf 'echo CURL2_RC=$?\n'
    printf 'echo /usr/lib/libsilex-dns.so > /etc/ld.so.preload\n'
    printf 'curl -s --max-time 20 http://example.com -o /tmp/c.html\n'
    sleep 10
    printf 'echo CURL3_RC=$?\n'
    sleep 1
    printf 'apis cat /tmp/c.html\n'
    sleep 3
    printf 'gai-test example.com\n'
    sleep 8
    printf 'poweroff -f\n'
    sleep 3
) | timeout -k 2 "${TIMEOUT:-300}" qemu-system-x86_64 \
    -machine q35 -accel tcg -cpu "${QEMU_CPU:-max}" -smp "${SMP:-2}" -m "${MEM:-1G}" -vga std \
    -display none -monitor none -serial stdio -no-reboot \
    -netdev user,id=n0 -device virtio-net-pci,netdev=n0,disable-legacy=on \
    -device isa-debug-exit,iobase=0xf4,iosize=4 -kernel "$FERRITE" -initrd "$vm/root.cpio" \
    -append 'console=ttyS0 ip=dhcp' > "$vm/serial.log" 2>&1 || rc=$?
cat "$vm/serial.log"
echo "dns-shim qemu rc=$rc"
set +e
gfail=0
grep -q 'mount proc ok' "$vm/serial.log" || { echo "GREPFAIL: mounts"; gfail=1; }
grep -q 'dnscache: resolv.conf ok' "$vm/serial.log" || { echo "GREPFAIL: resolv"; gfail=1; }
grep -q 'dnscache: miss example.com' "$vm/serial.log" || { echo "GREPFAIL: miss"; gfail=1; }
grep -q 'dnscache: hit example.com' "$vm/serial.log" || { echo "GREPFAIL: hit"; gfail=1; }
grep -q 'CURL1_RC=0' "$vm/serial.log" || { echo "GREPFAIL: curl1"; gfail=1; }
grep -q 'CURL2_RC=6' "$vm/serial.log" || { echo "GREPFAIL: control-fail"; gfail=1; }
grep -q 'CURL3_RC=0' "$vm/serial.log" || { echo "GREPFAIL: curl3"; gfail=1; }
grep -q 'Example Domain' "$vm/serial.log" || { echo "GREPFAIL: body"; gfail=1; }
grep -q 'GAI_OK' "$vm/serial.log" || { echo "GREPFAIL: gai"; gfail=1; }
grep -q 'dnscache: miss example.com aaaa' "$vm/serial.log" || { echo "GREPFAIL: aaaa"; gfail=1; }
grep -Eq 'GAI6_(OK|FAIL -2)' "$vm/serial.log" || { echo "GREPFAIL: gai6"; gfail=1; }
grep -q 'NX1_RC=-2' "$vm/serial.log" || { echo "GREPFAIL: nx1"; gfail=1; }
grep -q 'NX2_RC=-2' "$vm/serial.log" || { echo "GREPFAIL: nx2"; gfail=1; }
grep -q 'dnscache: neg nx.example.com' "$vm/serial.log" || { echo "GREPFAIL: neg"; gfail=1; }
grep -q 'dnscache: neg-hit nx.example.com' "$vm/serial.log" || { echo "GREPFAIL: neg-hit"; gfail=1; }
echo "dns-shim greps gfail=$gfail"
set -e
if [[ $gfail != 0 ]]; then exit 9; fi
[[ $rc = 0 || $rc = 1 || $rc = 124 ]] || exit "$rc"
