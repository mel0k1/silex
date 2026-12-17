#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use kurogane::env::Args;
use kurogane::fs;
use kurogane::io::{self};
use kurogane::net;
use kurogane::process;
use kurogane::signal::{self, SigAction};
use kurogane::time::{self, Timespec};

mod dns_cache;

global_asm!(
    ".globl _start",
    "_start:",
    "mov [{init_rsp}], rsp",
    "call {rust_main}",
    init_rsp = sym INIT_RSP,
    rust_main = sym rust_main,
);

static INIT_RSP: AtomicUsize = AtomicUsize::new(0);
static SIGUSR1_SEEN: AtomicBool = AtomicBool::new(false);

const VERSION: &str = env!("CARGO_PKG_VERSION");

extern "C" fn on_usr1(_: i32) {
    SIGUSR1_SEEN.store(true, Ordering::SeqCst);
}

extern "C" fn on_poweroff(_: i32) {
    process::reboot(kurogane::stat::RB_POWER_OFF).ok();
    process::exit(0)
}

extern "C" fn on_reboot(_: i32) {
    process::reboot(kurogane::stat::RB_AUTOBOOT).ok();
    process::exit(0)
}

fn rust_main() -> ! {
    banner();
    let args = unsafe { Args::from_sp(INIT_RSP.load(Ordering::Relaxed)) };
    let _ = io::write(io::STDOUT, b"args ok\n");
    if unsafe { args.has(b"smoke-child") } {
        io::write(io::STDOUT, b"exec ok\n").ok();
        process::exit(7);
    }
    if unsafe { args.has(b"--smoke") || args.has(b"smoke") } {
        smoke();
    }
    if unsafe { args.has(b"--init-test") } {
        init_test();
    }
    if unsafe { args.has(b"dnscache-test") } {
        dns_cache::run(dns_cache::TEST_PORT, upstream_arg(&args));
    }
    print_num(b"pid ", process::getpid() as u64, b"\n");
    if process::getpid() == 1 {
        init_main();
    }
    process::exit(0)
}

fn banner() {
    let _ = io::write(io::STDOUT, b"aetheris ");
    let _ = io::write(io::STDOUT, VERSION.as_bytes());
    let _ = io::write(io::STDOUT, b"\n");
}

fn dec(mut v: u64, buf: &mut [u8; 20]) -> &[u8] {
    let mut i = 20;
    loop {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    &buf[i..]
}

fn print_num(prefix: &[u8], v: u64, suffix: &[u8]) {
    let mut b = [0u8; 20];
    let _ = io::write(io::STDOUT, prefix);
    let _ = io::write(io::STDOUT, dec(v, &mut b));
    let _ = io::write(io::STDOUT, suffix);
}

fn mounts() {
    mount_one(b"proc\0", b"/proc\0");
    mount_one(b"sysfs\0", b"/sys\0");
    mount_one(b"devtmpfs\0", b"/dev\0");
}

fn mount_one(fstype: &[u8], target: &[u8]) {
    let r = kurogane::fs::mount(fstype, target, fstype, 0, b"");
    let name = &fstype[..fstype.len() - 1];
    let _ = io::write(io::STDOUT, b"mount ");
    let _ = io::write(io::STDOUT, name);
    match r {
        Ok(_) => {
            let _ = io::write(io::STDOUT, b" ok\n");
        }
        Err(e) => {
            let _ = io::write(io::STDOUT, b" fail ");
            let _ = io::write(io::STDOUT, e.name().as_bytes());
            let _ = io::write(io::STDOUT, b"\n");
        }
    }
}

fn cmdline_has(needle: &[u8]) -> bool {
    let fd = match io::open(b"/proc/cmdline\0", io::O_RDONLY, 0) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut buf = [0u8; 512];
    let n = io::read(fd, &mut buf).unwrap_or(0);
    let _ = io::close(fd);
    contains(&buf[..n], needle)
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || hay.len() < needle.len() {
        return false;
    }
    (0..=hay.len() - needle.len()).any(|i| &hay[i..i + needle.len()] == needle)
}

fn rdtsc() -> u64 {
    let lo: u32;
    let hi: u32;
    unsafe { core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nomem, nostack)) };
    ((hi as u64) << 32) | lo as u64
}

fn flush_delay() {
    let t0 = rdtsc();
    let mut i = 0;
    while i < 20_000_000 {
        if rdtsc().wrapping_sub(t0) > 50_000_000 {
            break;
        }
        i += 1;
    }
}

fn init_test() -> ! {
    mounts();
    init_checks();
    let _ = io::write(io::STDOUT, b"init ok\n");
    flush_delay();
    process::exit(0)
}

fn init_main() -> ! {
    mounts();
    ignore_boot_signals();
    power_signals();
    set_hostname();
    if !cmdline_has(b"silex-test") {
        start_dnscache();
    }
    if cmdline_has(b"silex-pivot") {
        pivot_main();
    }
    if cmdline_has(b"silex-test") {
        boot_checks();
        let _ = io::write(io::STDOUT, b"init ok\n");
        flush_delay();
        process::exit(0)
    }
    shell_loop()
}

fn power_signals() {
    let off = SigAction::new(on_poweroff, 0);
    unsafe { signal::sigaction(signal::SIGUSR1, &off, None) }.ok();
    let boot = SigAction::new(on_reboot, 0);
    unsafe { signal::sigaction(signal::SIGUSR2, &boot, None) }.ok();
}

fn set_hostname() {
    let mut buf = [0u8; 64];
    let mut n = 0usize;
    if let Ok(fd) = io::open(b"/etc/hostname\0", io::O_RDONLY, 0) {
        n = io::read(fd, &mut buf).unwrap_or(0);
        let _ = io::close(fd);
    }
    while n > 0 && (buf[n - 1] == b'\n' || buf[n - 1] == b'\r' || buf[n - 1] == b'\0') {
        n -= 1;
    }
    if n == 0 {
        buf[..5].copy_from_slice(b"silex");
        n = 5;
    }
    match process::sethostname(&buf[..n]) {
        Ok(_) => {
            let _ = io::write(io::STDOUT, b"hostname ok\n");
        }
        Err(e) => {
            let _ = io::write(io::STDOUT, b"hostname fail ");
            let _ = io::write(io::STDOUT, e.name().as_bytes());
            let _ = io::write(io::STDOUT, b"\n");
        }
    }
}

fn ignore_boot_signals() {
    let ign = SigAction::ign();
    unsafe { signal::sigaction(signal::SIGHUP, &ign, None) }.ok();
    unsafe { signal::sigaction(signal::SIGINT, &ign, None) }.ok();
    unsafe { signal::sigaction(signal::SIGTERM, &ign, None) }.ok();
}

/// Upstream argument of `dnscache-test UPSTREAM[:PORT]`, if any.
fn upstream_arg(args: &Args) -> Option<(u32, u16)> {
    let argc = args.argc();
    let mut i = 1;
    while i < argc {
        if let Some(a) = unsafe { args.arg(i) } {
            if a == b"dnscache-test" {
                let v = unsafe { args.arg(i + 1) }?;
                let colon = v.iter().position(|&c| c == b':');
                let (host, port) = match colon {
                    Some(p) => (&v[..p], {
                        let mut pv: u16 = 0;
                        for &c in &v[p + 1..] {
                            if !c.is_ascii_digit() {
                                break;
                            }
                            pv = pv.saturating_mul(10).saturating_add((c - b'0') as u16);
                        }
                        pv
                    }),
                    None => (&v[..], 53),
                };
                return net::inet_pton4(host).map(|ip| (ip, if port == 0 { 53 } else { port }));
            }
        }
        i += 1;
    }
    None
}

/// Point resolvers at the in-init DNS cache and fork its loop. If /etc is
/// not writable the cache is skipped and clients fall back to /proc/net/pnp.
fn start_dnscache() {
    match io::open(
        b"/etc/resolv.conf\0",
        io::O_WRONLY | io::O_CREAT | io::O_TRUNC,
        0o644,
    ) {
        Ok(fd) => {
            let ok = io::write(fd, b"nameserver 127.0.0.1\n").is_ok();
            let _ = io::close(fd);
            if !ok {
                return;
            }
        }
        Err(_) => return,
    }
    let _ = io::write(io::STDOUT, b"dnscache: resolv.conf ok\n");
    match unsafe { process::fork() } {
        Ok(0) => dns_cache::run(dns_cache::PORT, None),
        Ok(_) => {}
        Err(_) => {}
    }
}

fn shell_loop() -> ! {
    let shell = b"/bin/sh\0";
    let a0 = b"sh\0";
    let a1 = b"-i\0";
    let e0 = b"HOME=/\0";
    let e1 = b"TERM=linux\0";
    let e2 = b"PATH=/bin\0";
    loop {
        let pid = match unsafe { process::fork() } {
            Ok(0) => {
                let argv: [*const u8; 3] = [a0.as_ptr(), a1.as_ptr(), core::ptr::null()];
                let envp: [*const u8; 4] = [e0.as_ptr(), e1.as_ptr(), e2.as_ptr(), core::ptr::null()];
                let _ = unsafe { process::execve(shell, &argv, &envp) };
                let _ = io::write(io::STDERR, b"aetheris: cannot run /bin/sh\n");
                process::exit(1);
            }
            Ok(p) => p as i32,
            Err(_) => {
                let _ = io::write(io::STDERR, b"aetheris: fork failed\n");
                time::nanosleep(&Timespec::from_millis(1000)).ok();
                continue;
            }
        };
        loop {
            match process::wait4(-1, 0) {
                Ok((wp, _)) => {
                    if wp == pid {
                        break;
                    }
                }
                Err(e) if e.0 == 4 => continue,
                Err(_) => break,
            }
        }
        let _ = io::write(io::STDOUT, b"aetheris: shell exited, respawning\n");
        time::nanosleep(&Timespec::from_millis(500)).ok();
    }
}

fn root_dev(buf: &mut [u8]) -> Option<usize> {
    let fd = io::open(b"/proc/cmdline\0", io::O_RDONLY, 0).ok()?;
    let mut cl = [0u8; 512];
    let n = io::read(fd, &mut cl).unwrap_or(0);
    let _ = io::close(fd);
    let hay = &cl[..n];
    for key in [&b"pivotroot="[..], b"root="] {
        let klen = key.len();
        let mut i = 0;
        while i + klen <= hay.len() {
            if &hay[i..i + klen] == key {
                let start = i + klen;
                let mut end = start;
                while end < hay.len() && hay[end] != b' ' && hay[end] != b'\n' && hay[end] != b'\r' {
                    end += 1;
                }
                if end > start && end - start <= buf.len() {
                    buf[..end - start].copy_from_slice(&hay[start..end]);
                    return Some(end - start);
                }
                return None;
            }
            i += 1;
        }
    }
    None
}

fn die(msg: &[u8]) -> ! {
    let _ = io::write(io::STDERR, msg);
    flush_delay();
    process::exit(1)
}

fn pivot_main() -> ! {
    let mut dev = [0u8; 32];
    let dev_len = match root_dev(&mut dev) {
        Some(l) => l,
        None => die(b"aetheris: pivot: no root= in cmdline\n"),
    };
    let _ = fs::mkdir(b"/new\0", 0o755);
    if let Err(e) = fs::mount(&dev[..dev_len], b"/new\0", b"ext4\0", 0, b"") {
        let _ = io::write(io::STDERR, b"aetheris: pivot: ext4 mount failed: ");
        let _ = io::write(io::STDERR, e.name().as_bytes());
        let _ = io::write(io::STDERR, b"\n");
        flush_delay();
        process::exit(1)
    }
    let _ = io::write(io::STDOUT, b"pivot mount ok\n");
    let _ = fs::mkdir(b"/new/old\0", 0o755);
    if fs::chdir(b"/new\0").is_err() {
        die(b"aetheris: pivot: chdir /new failed\n");
    }
    if fs::pivot_root(b".\0", b"/new/old\0").is_err() {
        die(b"aetheris: pivot_root failed\n");
    }
    let _ = io::write(io::STDOUT, b"pivot ok\n");
    let a0 = b"init2\0";
    let argv: [*const u8; 2] = [a0.as_ptr(), core::ptr::null()];
    let e0 = b"PATH=/bin\0";
    let envp: [*const u8; 2] = [e0.as_ptr(), core::ptr::null()];
    let _ = io::write(io::STDOUT, b"pivot exec\n");
    unsafe { process::execve(b"/init2\0", &argv, &envp) }.ok();
    die(b"aetheris: pivot: exec /init2 failed\n")
}

fn init_checks() {
    signal_check();
    readdir_check();
    exec_check(b"init child ok");
    sleep_check();
    preempt_check();
}

fn boot_checks() {
    init_checks();
    reaper_check();
}

fn signal_check() {
    let act = SigAction::new(on_usr1, 0);
    if unsafe { signal::sigaction(signal::SIGUSR1, &act, None) }.is_err() {
        fail(b"sigaction");
    }
    if signal::kill(process::getpid() as i32, signal::SIGUSR1).is_err()
        || !SIGUSR1_SEEN.load(Ordering::SeqCst)
    {
        fail(b"signal");
    }
    let _ = io::write(io::STDOUT, b"signal ok\n");
}

fn sleep_check() {
    match time::clock_gettime(1) {
        Ok(ts) => print_num(b"clock ", ts.sec as u64, b"\n"),
        Err(e) => {
            let _ = io::write(io::STDOUT, b"clock fail ");
            let _ = io::write(io::STDOUT, e.name().as_bytes());
            let _ = io::write(io::STDOUT, b"\n");
        }
    }
    let _ = io::write(io::STDOUT, b"pre sleep\n");
    if time::nanosleep(&Timespec::from_millis(50)).is_ok() {
        let _ = io::write(io::STDOUT, b"sleep ok\n");
    } else {
        fail(b"sleep");
    }
}

fn preempt_check() {
    let mut pids = [0i32; 4];
    for slot in pids.iter_mut() {
        match unsafe { process::fork() } {
            Ok(0) => {
                let t0 = rdtsc();
                while rdtsc().wrapping_sub(t0) < 20_000_000 {}
                process::exit(0)
            }
            Ok(p) => *slot = p as i32,
            Err(_) => fail(b"preempt"),
        }
    }
    for pid in pids {
        match process::wait4(pid, 0) {
            Ok((_, st)) if process::exit_code(st) == 0 => {}
            _ => fail(b"preempt"),
        }
    }
    let _ = io::write(io::STDOUT, b"preempt ok\n");
}

fn reaper_check() {
    let spinner = match unsafe { process::fork() } {
        Ok(0) => {
            let t0 = rdtsc();
            while rdtsc().wrapping_sub(t0) < 10_000_000 {}
            process::exit(5)
        }
        Ok(p) => p as i32,
        Err(_) => fail(b"reaper"),
    };
    let _ = spinner;
    for i in 1..=16u64 {
        match unsafe { process::fork() } {
            Ok(0) => match unsafe { process::fork() } {
                Ok(0) => {
                    time::nanosleep(&Timespec::from_millis(20)).ok();
                    process::exit(100)
                }
                Ok(_) => process::exit((i & 0x7f) as i32),
                Err(_) => process::exit(1),
            },
            Ok(_) => {}
            Err(_) => fail(b"reaper"),
        }
    }
    let mut reaped = 0usize;
    let mut codes_ok = true;
    loop {
        if reaped == 33 {
            break;
        }
        match process::wait4(-1, 0) {
            Ok((_, st)) => {
                reaped += 1;
                let c = process::exit_code(st);
                let known = process::signaled(st)
                    || c == 0
                    || c == 5
                    || c == 100
                    || (1..=16).contains(&c);
                if !known {
                    codes_ok = false;
                }
            }
            Err(_) => break,
        }
    }
    if reaped != 33 || !codes_ok {
        print_num(b"reaper reaped ", reaped as u64, b"\n");
        fail(b"reaper");
    }
    let _ = io::write(io::STDOUT, b"reaper ok\n");
}

fn readdir_check() {
    let fd = match io::open(b"/\0", io::O_RDONLY, 0) {
        Ok(f) => f,
        Err(_) => fail(b"readdir"),
    };
    let mut buf = [0u8; 1024];
    match io::getdents64(fd, &mut buf) {
        Ok(n) => {
            let count = io::Dirents::new(&buf[..n]).count();
            if count == 0 {
                fail(b"readdir");
            }
            print_num(b"readdir ", count as u64, b" entries\n");
        }
        Err(_) => fail(b"readdir"),
    }
    let _ = io::close(fd);
}

fn exec_check(msg: &[u8]) {
    match unsafe { process::fork() } {
        Ok(0) => {
            let path = b"/proc/self/exe\0";
            let a0 = b"aetheris\0";
            let a1 = b"smoke-child\0";
            let argv: [*const u8; 3] = [a0.as_ptr(), a1.as_ptr(), core::ptr::null()];
            let envp: [*const u8; 1] = [core::ptr::null()];
            let _ = unsafe { process::execve(path, &argv, &envp) };
            process::exit(43);
        }
        Ok(pid) => match process::wait4(pid as i32, 0) {
            Ok((_, st)) if process::exit_code(st) == 7 => {
                let _ = io::write(io::STDOUT, msg);
                let _ = io::write(io::STDOUT, b"\n");
            }
            _ => fail(b"exec"),
        },
        Err(_) => fail(b"exec"),
    }
}

fn smoke() {
    print_num(b"pid ", process::getpid() as u64, b"\n");
    print_num(b"ppid ", process::getppid() as u64, b"\n");

    match unsafe { process::fork() } {
        Ok(0) => {
            let _ = io::write(io::STDOUT, b"fork child\n");
            process::exit(42);
        }
        Ok(pid) => match process::wait4(pid as i32, 0) {
            Ok((_, st)) if process::exit_code(st) == 42 => {
                let _ = io::write(io::STDOUT, b"fork wait ok\n");
            }
            _ => fail(b"fork"),
        },
        Err(_) => fail(b"fork"),
    }

    exec_check(b"exec ok confirmed");

    match io::open(b"/etc/hostname\0", io::O_RDONLY, 0) {
        Ok(fd) => {
            let mut buf = [0u8; 32];
            match io::read(fd, &mut buf) {
                Ok(n) => print_num(b"read ", n as u64, b" bytes\n"),
                Err(_) => {
                    let _ = io::write(io::STDOUT, b"read failed\n");
                }
            }
            let _ = io::close(fd);
        }
        Err(_) => {
            let _ = io::write(io::STDOUT, b"read skipped\n");
        }
    }

    sleep_check();
    readdir_check();
    signal_check();

    let _ = io::write(io::STDOUT, b"smoke ok\n");
    process::exit(0)
}

fn fail(stage: &[u8]) -> ! {
    let _ = io::write(io::STDERR, b"smoke fail: ");
    let _ = io::write(io::STDERR, stage);
    let _ = io::write(io::STDERR, b"\n");
    flush_delay();
    process::exit(1)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    let _ = io::write(io::STDERR, b"aetheris panic\n");
    flush_delay();
    process::exit(101)
}
