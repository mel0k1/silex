#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicUsize, Ordering};
use kurogane::env::Args;
use kurogane::io::{self};
use kurogane::process;

global_asm!(
    ".globl _start",
    "_start:",
    "mov [{init_rsp}], rsp",
    "call {rust_main}",
    init_rsp = sym INIT_RSP,
    rust_main = sym rust_main,
);

static INIT_RSP: AtomicUsize = AtomicUsize::new(0);

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn rust_main() -> ! {
    let args = unsafe { Args::from_sp(INIT_RSP.load(Ordering::Relaxed)) };
    banner();
    if unsafe { args.has(b"smoke-child") } {
        io::write(io::STDOUT, b"exec ok\n").ok();
        process::exit(7);
    }
    if unsafe { args.has(b"--smoke") || args.has(b"smoke") } {
        smoke();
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
                let _ = io::write(io::STDOUT, b"exec ok confirmed\n");
            }
            _ => fail(b"exec"),
        },
        Err(_) => fail(b"exec"),
    }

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

    let _ = io::write(io::STDOUT, b"smoke ok\n");
    process::exit(0)
}

fn fail(stage: &[u8]) -> ! {
    let _ = io::write(io::STDERR, b"smoke fail: ");
    let _ = io::write(io::STDERR, stage);
    let _ = io::write(io::STDERR, b"\n");
    process::exit(1)
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    let _ = io::write(io::STDERR, b"aetheris panic\n");
    process::exit(101)
}
