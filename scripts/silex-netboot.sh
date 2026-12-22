#!/bin/bash
# Boot Silex with user networking (SLIRP): DHCP, the in-init DNS cache,
# and wget against a host-side HTTP server. Usage: silex-netboot.sh --test
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(pwd)
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
mode=${1:---test}
if [[ -n ${BOOTTRACE:-} ]]; then
    set -x
fi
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
(cd userland/kurogane && cargo build --release)
NETTEST=userland/kurogane/target/x86_64-unknown-none/release/nettest
mkdir -p build
vm=$(mktemp -d build/silex-netboot.XXXXXXXX)
vm="$(readlink -f "$vm")"
trap 'rm -rf -- "$vm"' EXIT
mkdir -p "$vm/root"/{bin,dev,etc,proc,sys,tmp}
mkdir -p "$vm/www"
printf 'silex\n' > "$vm/root/etc/hostname"
cp "$AETHERIS" "$vm/root/init"
chmod 755 "$vm/root/init"
cp "$APIS" "$vm/root/bin/apis"
chmod 755 "$vm/root/bin/apis"
for a in cat ls ps pidof netcat wget poweroff reboot echo env cp free grep head mkdir mv rm sync tail touch uptime wc true false ln chmod date sleep sort uniq df du find xargs kill uname dmesg; do ln -s apis "$vm/root/bin/$a"; done
cp "$DASHELL" "$vm/root/bin/sh"
chmod 755 "$vm/root/bin/sh"
cp "$NETTEST" "$vm/root/bin/nettest"
chmod 755 "$vm/root/bin/nettest"
printf 'WGET_BODY_OK\nserved-over-slirp\n' > "$vm/www/hello.txt"
(cd "$vm/www" && python3 -m http.server 24690 --bind 0.0.0.0 > "$vm/http.log" 2>&1) &
HTTPPID=$!
trap 'kill $HTTPPID 2>/dev/null || true; rm -rf -- "$vm"' EXIT
sleep 0.4
curl -s http://127.0.0.1:24690/hello.txt | grep -q WGET_BODY_OK || echo HOST_HTTP_FAIL
if command -v cpio >/dev/null 2>&1; then
    (cd "$vm/root"; find . | sort | cpio -o -H newc -R 0:0 --quiet) > "$vm/root.cpio"
else
    (cd "$vm/root"; find . | sort | python3 "$root/scripts/mkcpio.py") > "$vm/root.cpio"
fi
rc=0
(
    sleep 30
    printf 'nettest dnsauto example.com\n'
    sleep 6
    printf 'nettest dnsauto example.com\n'
    sleep 3
    printf 'apis netcat 10.0.2.2 24690 </dev/null\n'
    sleep 4
    printf 'apis wget http://10.0.2.2:24690/hello.txt\n'
    sleep 5
    printf 'apis wget http://example.com -O /tmp/e.html\n'
    sleep 8
    printf 'apis cat /hello.txt\n'
    sleep 3
    printf 'apis cat /etc/resolv.conf\n'
    sleep 2
    printf 'apis cat /proc/net/pnp\n'
    sleep 2
    printf 'poweroff -f\n'
    sleep 3
) | timeout -k 2 "${TIMEOUT:-240}" qemu-system-x86_64 \
    -machine q35 -accel tcg -cpu "${QEMU_CPU:-max}" -smp "${SMP:-2}" -m "${MEM:-1G}" -vga std \
    -display none -monitor none -serial stdio -no-reboot \
    -netdev user,id=n0 -device virtio-net-pci,netdev=n0,disable-legacy=on \
    -device isa-debug-exit,iobase=0xf4,iosize=4 -kernel "$FERRITE" -initrd "$vm/root.cpio" \
    -append 'console=ttyS0 ip=dhcp' > "$vm/serial.log" 2>&1 || rc=$?
cat "$vm/serial.log"
echo "netboot qemu rc=$rc"
echo "--- http server log:"
cat "$vm/http.log" 2>/dev/null || true
set +e
gfail=0
grep -q 'mount proc ok' "$vm/serial.log" || { echo "GREPFAIL: mounts"; gfail=1; }
grep -q 'dnscache: resolv.conf ok' "$vm/serial.log" || { echo "GREPFAIL: resolv"; gfail=1; }
grep -q '#PROTO: DHCP' "$vm/serial.log" || { echo "GREPFAIL: dhcp-pnp"; gfail=1; }
grep -q 'nameserver 10.0.2.3' "$vm/serial.log" || { echo "GREPFAIL: pnp-dns"; gfail=1; }
test "$(grep -c 'KURO_DNSAUTO_OK' "$vm/serial.log")" -ge 2 || { echo "GREPFAIL: dnsauto"; gfail=1; }
grep -q 'dnscache: miss example.com' "$vm/serial.log" || { echo "GREPFAIL: miss"; gfail=1; }
grep -q 'dnscache: hit example.com' "$vm/serial.log" || { echo "GREPFAIL: hit"; gfail=1; }
grep -q 'wget: saved hello.txt' "$vm/serial.log" || { echo "GREPFAIL: wget-saved"; gfail=1; }
grep -q 'WGET_BODY_OK' "$vm/serial.log" || { echo "GREPFAIL: wget-body"; gfail=1; }
grep -q '^nameserver 127.0.0.1' "$vm/serial.log" || { echo "GREPFAIL: resolv-content"; gfail=1; }
echo "netboot greps gfail=$gfail"
set -e
if [[ $gfail != 0 ]]; then exit 9; fi
[[ $rc = 0 || $rc = 1 || $rc = 124 ]] || exit "$rc"
