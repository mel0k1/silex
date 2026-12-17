#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;
use core::ptr::{addr_of, addr_of_mut};
use core::sync::atomic::{AtomicUsize, Ordering};
use kurogane::env::Args;
use kurogane::errno::Errno;
use kurogane::io::{self};
use kurogane::process;
use kurogane::stat::{self, Stat};

const VERSION: &str = env!("CARGO_PKG_VERSION");

const ARENA_CAP: usize = 96 * 1024;
const ENT_MAX: usize = 512;
const NUM_MAX: usize = 512;
const READBUF: usize = 4096;
const ENVADD_CAP: usize = 4096;

global_asm!(
    ".globl _start",
    "_start:",
    "mov [{init_rsp}], rsp",
    "call {rust_main}",
    init_rsp = sym INIT_RSP,
    rust_main = sym rust_main,
);

static INIT_RSP: AtomicUsize = AtomicUsize::new(0);
static mut ARENA: [u8; ARENA_CAP] = [0; ARENA_CAP];
static mut OFFS: [u32; ENT_MAX] = [0; ENT_MAX];
static mut LENS: [u16; ENT_MAX] = [0; ENT_MAX];
static mut NUM1: [i64; NUM_MAX] = [0; NUM_MAX];
static mut NUM2: [i64; NUM_MAX] = [0; NUM_MAX];
static mut NCOUNT: usize = 0;
static mut ENVADD: [u8; ENVADD_CAP] = [0; ENVADD_CAP];
static mut ENVADD_N: usize = 0;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    process::exit(101)
}

fn out(b: &[u8]) {
    let _ = io::write(io::STDOUT, b);
}

fn err_out(b: &[u8]) {
    let _ = io::write(io::STDERR, b);
}

fn dec(mut v: u64, buf: &mut [u8; 20]) -> &[u8] {
    let mut i = 20;
    if v == 0 {
        buf[19] = b'0';
        return &buf[19..20];
    }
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

fn write_num(b: u64) {
    let mut d = [0u8; 20];
    out(dec(b, &mut d));
}

fn write_pad(v: i64, w: usize) {
    let mut d = [0u8; 20];
    let s = dec(v.unsigned_abs(), &mut d);
    let mut total = s.len();
    if v < 0 {
        total += 1;
    }
    let mut pad = w.saturating_sub(total);
    while pad > 0 {
        out(&[b' ']);
        pad -= 1;
    }
    if v < 0 {
        out(&[b'-']);
    }
    out(s);
}

fn eq(a: &[u8], b: &[u8]) -> bool {
    a == b
}

fn basename(p: &[u8]) -> &[u8] {
    match p.iter().rposition(|&c| c == b'/') {
        Some(i) => &p[i + 1..],
        None => p,
    }
}

fn strip0(p: &[u8]) -> &[u8] {
    if p.ends_with(&[0u8]) {
        &p[..p.len() - 1]
    } else {
        p
    }
}

fn err_msg(app: &[u8], path: &[u8], e: Errno) {
    err_out(b"apis: ");
    err_out(app);
    err_out(b": ");
    err_out(strip0(path));
    err_out(b": ");
    err_out(e.name().as_bytes());
    err_out(b"\n");
}

fn read_file(path: &[u8], buf: &mut [u8]) -> Result<usize, Errno> {
    let fd = io::open(path, io::O_RDONLY, 0)?;
    let mut tot = 0;
    loop {
        if tot >= buf.len() {
            break;
        }
        match io::read(fd, &mut buf[tot..]) {
            Ok(0) => break,
            Ok(n) => tot += n,
            Err(e) if e.0 == 4 => continue,
            Err(e) => {
                let _ = io::close(fd);
                return Err(e);
            }
        }
    }
    let _ = io::close(fd);
    Ok(tot)
}

fn offs_at(i: usize) -> u32 {
    unsafe { (addr_of!(OFFS) as *const u32).add(i).read() }
}

fn lens_at(i: usize) -> u16 {
    unsafe { (addr_of!(LENS) as *const u16).add(i).read() }
}

unsafe fn name_at(i: usize) -> &'static [u8] {
    let off = offs_at(i) as usize;
    let len = lens_at(i) as usize;
    unsafe { core::slice::from_raw_parts((addr_of!(ARENA) as *const u8).add(off), len) }
}

unsafe fn num1_at(i: usize) -> i64 {
    unsafe { (addr_of!(NUM1) as *const i64).add(i).read() }
}

unsafe fn arena_reset() {
    unsafe { addr_of_mut!(NCOUNT).write(0) }
}

unsafe fn arena_count() -> usize {
    unsafe { addr_of!(NCOUNT).read() }
}

unsafe fn arena_push(name: &[u8], n1: i64, n2: i64) -> bool {
    let n = unsafe { arena_count() };
    if n >= ENT_MAX {
        return false;
    }
    let off = if n == 0 {
        0usize
    } else {
        (offs_at(n - 1) + lens_at(n - 1) as u32) as usize
    };
    if off + name.len() > ARENA_CAP {
        return false;
    }
    unsafe {
        core::ptr::copy_nonoverlapping(name.as_ptr(), (addr_of!(ARENA) as *mut u8).add(off), name.len());
        (addr_of!(OFFS) as *mut u32).add(n).write(off as u32);
        (addr_of!(LENS) as *mut u16).add(n).write(name.len() as u16);
        (addr_of!(NUM1) as *mut i64).add(n).write(n1);
        (addr_of!(NUM2) as *mut i64).add(n).write(n2);
        addr_of_mut!(NCOUNT).write(n + 1);
    }
    true
}

fn swap_ent(a: usize, b: usize) {
    unsafe {
        let (oa, la, na, nb) = (offs_at(a), lens_at(a), num1_at(a), (addr_of!(NUM2) as *const i64).add(a).read());
        (addr_of!(OFFS) as *mut u32).add(a).write(offs_at(b));
        (addr_of!(LENS) as *mut u16).add(a).write(lens_at(b));
        (addr_of!(NUM1) as *mut i64).add(a).write((addr_of!(NUM1) as *const i64).add(b).read());
        (addr_of!(NUM2) as *mut i64).add(a).write((addr_of!(NUM2) as *const i64).add(b).read());
        (addr_of!(OFFS) as *mut u32).add(b).write(oa);
        (addr_of!(LENS) as *mut u16).add(b).write(la);
        (addr_of!(NUM1) as *mut i64).add(b).write(na);
        (addr_of!(NUM2) as *mut i64).add(b).write(nb);
    }
}

fn sort_by_name() {
    unsafe {
        let n = arena_count();
        let mut i = 1;
        while i < n {
            let mut j = i;
            while j > 0 && name_at(j) < name_at(j - 1) {
                swap_ent(j, j - 1);
                j -= 1;
            }
            i += 1;
        }
    }
}

fn sort_by_num1() {
    unsafe {
        let n = arena_count();
        let mut i = 1;
        while i < n {
            let mut j = i;
            while j > 0 && num1_at(j) < num1_at(j - 1) {
                swap_ent(j, j - 1);
                j -= 1;
            }
            i += 1;
        }
    }
}

fn cat(args: &Args, first: usize) -> i32 {
    let mut rc = 0;
    let argc = args.argc();
    if first >= argc {
        let mut buf = [0u8; READBUF];
        loop {
            match io::read(io::STDIN, &mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if io::write(io::STDOUT, &buf[..n]).is_err() {
                        return 1;
                    }
                }
                Err(e) if e.0 == 4 => continue,
                Err(e) => {
                    err_msg(b"cat", b"stdin", e);
                    return 1;
                }
            }
        }
        return rc;
    }
    let mut i = first;
    while i < argc {
        let path = unsafe { args.arg(i) }.unwrap_or(b"");
        match io::open(path, io::O_RDONLY, 0) {
            Ok(fd) => {
                let mut buf = [0u8; READBUF];
                loop {
                    match io::read(fd, &mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if io::write(io::STDOUT, &buf[..n]).is_err() {
                                rc = 1;
                                break;
                            }
                        }
                        Err(e) if e.0 == 4 => continue,
                        Err(e) => {
                            err_msg(b"cat", path, e);
                            rc = 1;
                            break;
                        }
                    }
                }
                let _ = io::close(fd);
            }
            Err(e) => {
                err_msg(b"cat", path, e);
                rc = 1;
            }
        }
        i += 1;
    }
    rc
}

fn mode_char(st: &Stat) -> u8 {
    match st.kind() {
        stat::S_IFDIR => b'd',
        stat::S_IFCHR => b'c',
        stat::S_IFBLK => b'b',
        stat::S_IFREG => b'-',
        stat::S_IFIFO => b'p',
        stat::S_IFLNK => b'l',
        stat::S_IFSOCK => b's',
        _ => b'?',
    }
}

fn print_long(name: &[u8], st: &Stat) {
    let mut m = [b'-'; 10];
    m[0] = mode_char(st);
    let bits = st.mode_bits();
    let table: [(u32, usize, u8); 9] = [
        (0o400, 1, b'r'),
        (0o200, 2, b'w'),
        (0o100, 3, b'x'),
        (0o040, 4, b'r'),
        (0o020, 5, b'w'),
        (0o010, 6, b'x'),
        (0o004, 7, b'r'),
        (0o002, 8, b'w'),
        (0o001, 9, b'x'),
    ];
    for &(bit, pos, ch) in &table {
        if bits & bit != 0 {
            m[pos] = ch;
        }
    }
    out(&m);
    out(&[b' ']);
    write_pad(st.nlink as i64, 3);
    out(&[b' ']);
    write_num(st.size as u64);
    out(&[b' ']);
    out(name);
    out(b"\n");
}

fn list_dir(dir: &[u8], long: bool) -> i32 {
    let mut rc = 0;
    unsafe { arena_reset() };
    let mut dbuf = [0u8; 8192];
    let fd = match io::open(dir, io::O_RDONLY, 0) {
        Ok(f) => f,
        Err(e) => {
            err_msg(b"ls", dir, e);
            return 1;
        }
    };
    loop {
        match io::getdents64(fd, &mut dbuf) {
            Ok(0) => break,
            Ok(n) => {
                for d in io::Dirents::new(&dbuf[..n]) {
                    let nm = d.name;
                    if eq(nm, b".") || eq(nm, b"..") {
                        continue;
                    }
                    unsafe { arena_push(nm, 0, 0) };
                }
            }
            Err(e) if e.0 == 4 => continue,
            Err(e) => {
                err_msg(b"ls", dir, e);
                rc = 1;
                break;
            }
        }
    }
    let _ = io::close(fd);
    sort_by_name();
    let n = unsafe { arena_count() };
    let mut j = 0;
    while j < n {
        let name = unsafe { name_at(j) };
        if long {
            let mut full = [0u8; 1024];
            let mut fl = 0;
            if fl < full.len() {
                let take = dir.len().min(full.len() - fl);
                full[fl..fl + take].copy_from_slice(&dir[..take]);
                fl += take;
            }
            if fl < full.len() && !dir.ends_with(b"/") {
                full[fl] = b'/';
                fl += 1;
            }
            if fl < full.len() {
                let take = name.len().min(full.len() - fl);
                full[fl..fl + take].copy_from_slice(name);
                fl += take;
            }
            match stat::lstat(&full[..fl]) {
                Ok(st) => print_long(name, &st),
                Err(e) => {
                    err_msg(b"ls", &full[..fl], e);
                    rc = 1;
                }
            }
        } else {
            out(name);
            out(b"\n");
        }
        j += 1;
    }
    rc
}

fn ls(args: &Args, first: usize) -> i32 {
    let mut long = false;
    let mut np = 0usize;
    let argc = args.argc();
    let mut i = first;
    while i < argc {
        let a = unsafe { args.arg(i) }.unwrap_or(b"");
        if eq(a, b"-l") {
            long = true;
        } else {
            np += 1;
        }
        i += 1;
    }
    let multi = np > 1;
    let mut rc = 0;
    let mut shown = 0usize;
    let mut i = first;
    while i < argc {
        let a = unsafe { args.arg(i) }.unwrap_or(b"");
        if eq(a, b"-l") {
            i += 1;
            continue;
        }
        shown += 1;
        rc |= handle_path(a, long, multi && shown > 0);
        i += 1;
    }
    if np == 0 {
        rc |= handle_path(b".\0", long, false);
    }
    rc
}

fn handle_path(p: &[u8], long: bool, header: bool) -> i32 {
    match stat::stat(p) {
        Ok(st) => {
            let disp = strip0(p);
            if st.is_dir() {
                if header {
                    out(disp);
                    out(b":\n");
                }
                list_dir(p, long)
            } else if long {
                print_long(disp, &st);
                0
            } else {
                out(disp);
                out(b"\n");
                0
            }
        }
        Err(e) => {
            err_msg(b"ls", p, e);
            1
        }
    }
}

fn parse_num(s: &[u8]) -> i64 {
    let mut v: i64 = 0;
    for &c in s {
        if !c.is_ascii_digit() {
            break;
        }
        v = v * 10 + (c - b'0') as i64;
    }
    v
}

fn ps() -> i32 {
    unsafe { arena_reset() };
    let mut dbuf = [0u8; 8192];
    let fd = match io::open(b"/proc\0", io::O_RDONLY, 0) {
        Ok(f) => f,
        Err(e) => {
            err_msg(b"ps", b"/proc\0", e);
            return 1;
        }
    };
    loop {
        match io::getdents64(fd, &mut dbuf) {
            Ok(0) => break,
            Ok(n) => {
                for d in io::Dirents::new(&dbuf[..n]) {
                    let nm = d.name;
                    if nm.is_empty() || !nm[0].is_ascii_digit() {
                        continue;
                    }
                    unsafe { arena_push(nm, parse_num(nm), 0) };
                }
            }
            Err(e) if e.0 == 4 => continue,
            Err(e) => {
                err_msg(b"ps", b"/proc\0", e);
                let _ = io::close(fd);
                return 1;
            }
        }
    }
    let _ = io::close(fd);
    sort_by_num1();
    let n = unsafe { arena_count() };
    out(b"  PID  PPID S COMMAND\n");
    let mut rc = 0;
    let mut j = 0;
    while j < n {
        let pid = unsafe { num1_at(j) };
        if pid <= 0 {
            j += 1;
            continue;
        }
        let mut sbuf = [0u8; 1024];
        let mut path = [0u8; 64];
        let mut tmp = [0u8; 20];
        let ds = dec(pid as u64, &mut tmp);
        let mut pl = 6;
        path[..6].copy_from_slice(b"/proc/");
        path[pl..pl + ds.len()].copy_from_slice(ds);
        pl += ds.len();
        path[pl..pl + 5].copy_from_slice(b"/stat");
        pl += 5;
        match read_file(&path[..pl], &mut sbuf) {
            Ok(len) => {
                let s = &sbuf[..len];
                let l = s.iter().position(|&c| c == b'(');
                let r = s.iter().rposition(|&c| c == b')');
                if let (Some(l), Some(r)) = (l, r) {
                    if r + 2 < s.len() {
                        let comm = &s[l + 1..r];
                        let state = s[r + 2];
                        let mut rest = &s[r + 3..];
                        while !rest.is_empty() && rest[0] == b' ' {
                            rest = &rest[1..];
                        }
                        let ppid = parse_num(rest);
                        write_pad(pid, 5);
                        out(&[b' ']);
                        write_pad(ppid, 5);
                        out(&[b' ']);
                        out(&[state]);
                        out(&[b' ']);
                        out(comm);
                        out(b"\n");
                    }
                }
            }
            Err(e) => {
                if e.0 == 2 || e.0 == 3 {
                    j += 1;
                    continue;
                }
                err_msg(b"ps", &path[..pl], e);
                rc = 1;
            }
        }
        j += 1;
    }
    rc
}

fn echo_flags(a: &[u8], newline: &mut bool, escapes: &mut bool) -> bool {
    if a.len() < 2 || a[0] != b'-' {
        return false;
    }
    let mut ok = true;
    for &c in &a[1..] {
        match c {
            b'n' => *newline = false,
            b'e' => *escapes = true,
            b'E' => *escapes = false,
            _ => {
                ok = false;
                break;
            }
        }
    }
    ok
}

fn hexval(c: u8) -> u32 {
    match c {
        b'0'..=b'9' => (c - b'0') as u32,
        b'a'..=b'f' => (c - b'a') as u32 + 10,
        b'A'..=b'F' => (c - b'A') as u32 + 10,
        _ => 0,
    }
}

fn echo_escapes(s: &[u8], newline: &mut bool) -> bool {
    let mut i = 0usize;
    while i < s.len() {
        let c = s[i];
        if c != b'\\' || i + 1 >= s.len() {
            out(&s[i..i + 1]);
            i += 1;
            continue;
        }
        let e = s[i + 1];
        match e {
            b'\\' => out(b"\\"),
            b'a' => out(&[0x07]),
            b'b' => out(&[0x08]),
            b'e' => out(&[0x1b]),
            b'f' => out(&[0x0c]),
            b'n' => out(&[0x0a]),
            b'r' => out(&[0x0d]),
            b't' => out(&[0x09]),
            b'v' => out(&[0x0b]),
            b'c' => {
                *newline = false;
                return false;
            }
            b'0' => {
                let mut v = 0u32;
                let mut d = 0usize;
                while d < 3 && i + 2 + d < s.len() && (b'0'..=b'7').contains(&s[i + 2 + d]) {
                    v = v * 8 + (s[i + 2 + d] - b'0') as u32;
                    d += 1;
                }
                out(&[v as u8]);
                i += d;
            }
            c @ b'1'..=b'7' => {
                let mut v = (c - b'0') as u32;
                let mut d = 0usize;
                while d < 2 && i + 2 + d < s.len() && (b'0'..=b'7').contains(&s[i + 2 + d]) {
                    v = v * 8 + (s[i + 2 + d] - b'0') as u32;
                    d += 1;
                }
                out(&[v as u8]);
                i += d;
            }
            b'x' => {
                let mut v = 0u32;
                let mut d = 0usize;
                while d < 2 && i + 2 + d < s.len() && s[i + 2 + d].is_ascii_hexdigit() {
                    v = v * 16 + hexval(s[i + 2 + d]);
                    d += 1;
                }
                if d > 0 {
                    out(&[v as u8]);
                    i += d;
                } else {
                    out(b"\\x");
                }
            }
            _ => {
                out(&[b'\\']);
                out(&[e]);
            }
        }
        i += 2;
    }
    true
}

fn echo(args: &Args, first: usize) -> i32 {
    let argc = args.argc();
    let mut newline = true;
    let mut escapes = false;
    let mut i = first;
    while i < argc {
        let a = unsafe { args.arg(i) }.unwrap_or(b"");
        if !echo_flags(a, &mut newline, &mut escapes) {
            break;
        }
        i += 1;
    }
    let mut first_out = true;
    while i < argc {
        let a = unsafe { args.arg(i) }.unwrap_or(b"");
        if !first_out {
            out(&[b' ']);
        }
        first_out = false;
        if escapes {
            if !echo_escapes(a, &mut newline) {
                return 0;
            }
        } else {
            out(a);
        }
        i += 1;
    }
    if newline {
        out(b"\n");
    }
    0
}

fn env_add_push(kv: &[u8]) -> bool {
    let n = unsafe { addr_of!(ENVADD_N).read() };
    if n + kv.len() + 1 > ENVADD_CAP {
        return false;
    }
    unsafe {
        core::ptr::copy_nonoverlapping(kv.as_ptr(), (addr_of!(ENVADD) as *mut u8).add(n), kv.len());
        (addr_of!(ENVADD) as *mut u8).add(n + kv.len()).write(0);
        addr_of_mut!(ENVADD_N).write(n + kv.len() + 1);
    }
    true
}

unsafe fn env_add_at(i: usize) -> Option<(*const u8, usize)> {
    let n = unsafe { addr_of!(ENVADD_N).read() };
    if i >= n {
        return None;
    }
    let base = addr_of!(ENVADD) as *const u8;
    let mut e = i;
    unsafe {
        while base.add(e).read() != 0 {
            e += 1;
        }
    }
    Some((unsafe { base.add(i) }, e + 1))
}

fn env_kept(e: &[u8], unset: &[Option<&'static [u8]>]) -> bool {
    for u in unset {
        if let Some(u) = u {
            if e.len() > u.len() && e.starts_with(u) && e[u.len()] == b'=' {
                return false;
            }
        }
    }
    true
}

fn env_cmd(args: &Args, first: usize) -> i32 {
    unsafe { addr_of_mut!(ENVADD_N).write(0) };
    let argc = args.argc();
    let mut i = first;
    let mut empty = false;
    let mut unset: [Option<&'static [u8]>; 16] = [None; 16];
    let mut unset_n = 0usize;
    while i < argc {
        let a = unsafe { args.arg(i) }.unwrap_or(b"");
        if eq(a, b"--") {
            i += 1;
            break;
        }
        if eq(a, b"-i") {
            empty = true;
            i += 1;
            continue;
        }
        if eq(a, b"-u") {
            i += 1;
            if i >= argc {
                err_out(b"apis: env: -u requires a name\n");
                return 125;
            }
            if unset_n < unset.len() {
                unset[unset_n] = unsafe { args.arg(i) };
                unset_n += 1;
            }
            i += 1;
            continue;
        }
        if a.contains(&b'=') {
            if !env_add_push(a) {
                err_out(b"apis: env: environment too large\n");
                return 125;
            }
            i += 1;
            continue;
        }
        break;
    }
    if i >= argc {
        if !empty {
            let mut n = 0;
            loop {
                let e = match unsafe { args.env(n) } {
                    Some(e) => e,
                    None => break,
                };
                n += 1;
                if env_kept(e, &unset[..unset_n]) {
                    out(e);
                    out(b"\n");
                }
            }
        }
        let mut p = 0usize;
        loop {
            let (ptr, next) = match unsafe { env_add_at(p) } {
                Some(v) => v,
                None => break,
            };
            out(unsafe { core::slice::from_raw_parts(ptr, next - 1 - p) });
            out(b"\n");
            p = next;
        }
        return 0;
    }
    let cmd = unsafe { args.arg(i) }.unwrap_or(b"");
    let path = unsafe { args.getenv(b"PATH") }.unwrap_or(b"/bin");
    let mut argv: [*const u8; 64] = [core::ptr::null(); 64];
    let mut ai = 0usize;
    let mut j = i;
    while j < argc && ai + 1 < argv.len() {
        if let Some(a) = unsafe { args.arg(j) } {
            argv[ai] = a.as_ptr();
            ai += 1;
        }
        j += 1;
    }
    let mut envp: [*const u8; 256] = [core::ptr::null(); 256];
    let mut ei = 0usize;
    if !empty {
        let mut n = 0;
        loop {
            if ei + 1 >= envp.len() {
                break;
            }
            let e = match unsafe { args.env(n) } {
                Some(e) => e,
                None => break,
            };
            n += 1;
            if env_kept(e, &unset[..unset_n]) {
                envp[ei] = e.as_ptr();
                ei += 1;
            }
        }
    }
    let mut p = 0usize;
    loop {
        if ei + 1 >= envp.len() {
            break;
        }
        let (ptr, next) = match unsafe { env_add_at(p) } {
            Some(v) => v,
            None => break,
        };
        envp[ei] = ptr;
        ei += 1;
        p = next;
    }
    match unsafe { process::fork() } {
        Ok(0) => {
            if cmd.contains(&b'/') {
                if let Err(e) = unsafe { process::execve(cmd, &argv, &envp) } {
                    err_msg(b"env", cmd, e);
                    if e.0 == 2 {
                        process::exit(127);
                    }
                    process::exit(126);
                }
                process::exit(0)
            }
            let mut pbuf = [0u8; 1024];
            let mut dl = 0usize;
            let mut k = 0usize;
            loop {
                let at_end = k == path.len();
                if at_end || path[k] == b':' {
                    let dir = &path[dl..k];
                    dl = k + 1;
                    let total = dir.len() + 1 + cmd.len();
                    if total < pbuf.len() {
                        pbuf[..dir.len()].copy_from_slice(dir);
                        pbuf[dir.len()] = b'/';
                        pbuf[dir.len() + 1..total].copy_from_slice(cmd);
                        pbuf[total] = 0;
                        match unsafe { process::execve(&pbuf[..total], &argv, &envp) } {
                            Ok(()) => process::exit(0),
                            Err(e) => {
                                if e.0 != 2 {
                                    err_msg(b"env", &pbuf[..total], e);
                                    process::exit(126);
                                }
                            }
                        }
                    }
                    if at_end {
                        break;
                    }
                }
                k += 1;
            }
            err_msg(b"env", cmd, Errno(2));
            process::exit(127)
        }
        Ok(pid) => match process::wait4(pid as i32, 0) {
            Ok((_, status)) => {
                if process::signaled(status) {
                    128 + (status & 0x7f)
                } else {
                    process::exit_code(status)
                }
            }
            Err(_) => 1,
        },
        Err(_) => {
            err_out(b"apis: env: fork failed\n");
            1
        }
    }
}

fn poweroff() -> i32 {
    match process::reboot(stat::RB_POWER_OFF) {
        Ok(()) => 0,
        Err(e) => {
            err_out(b"apis: poweroff: ");
            err_out(e.name().as_bytes());
            err_out(b"\n");
            1
        }
    }
}

fn do_reboot() -> i32 {
    match process::reboot(stat::RB_AUTOBOOT) {
        Ok(()) => 0,
        Err(e) => {
            err_out(b"apis: reboot: ");
            err_out(e.name().as_bytes());
            err_out(b"\n");
            1
        }
    }
}

fn version() -> i32 {
    out(b"apis ");
    out(VERSION.as_bytes());
    out(b" (silex)\n");
    0
}

fn usage() -> i32 {
    err_out(b"apis: cat, echo, env, ls, ps, poweroff, reboot, version\n");
    1
}

fn rust_main() -> i32 {
    let args = unsafe { Args::from_sp(INIT_RSP.load(Ordering::Relaxed)) };
    let argv0 = unsafe { args.arg(0) }.unwrap_or(b"apis");
    let mut name = basename(argv0);
    let mut first = 1usize;
    if name.is_empty() || eq(name, b"apis") {
        if args.argc() < 2 {
            return usage();
        }
        name = unsafe { args.arg(1) }.unwrap_or(b"");
        first = 2;
    }
    let code = if eq(name, b"cat") {
        cat(&args, first)
    } else if eq(name, b"echo") {
        echo(&args, first)
    } else if eq(name, b"env") {
        env_cmd(&args, first)
    } else if eq(name, b"ls") {
        ls(&args, first)
    } else if eq(name, b"ps") {
        ps()
    } else if eq(name, b"poweroff") {
        poweroff()
    } else if eq(name, b"reboot") {
        do_reboot()
    } else if eq(name, b"version") {
        version()
    } else {
        usage()
    };
    process::exit(code & 0xff)
}
