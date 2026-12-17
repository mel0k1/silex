#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;
use core::ptr::{addr_of, addr_of_mut};
use core::sync::atomic::{AtomicUsize, Ordering};
use kurogane::env::Args;
use kurogane::errno::Errno;
use kurogane::fs;
use kurogane::io::{self};
use kurogane::process;
use kurogane::stat::{self, Stat};
use kurogane::time;

const VERSION: &str = env!("CARGO_PKG_VERSION");

const ARENA_CAP: usize = 96 * 1024;
const ENT_MAX: usize = 512;
const NUM_MAX: usize = 512;
const READBUF: usize = 4096;
const ENVADD_CAP: usize = 4096;
const TAIL_CAP: usize = 65536;
const LBUF_CAP: usize = 8192;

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
static mut TAILBUF: [u8; TAIL_CAP] = [0; TAIL_CAP];
static mut LBUF: [u8; LBUF_CAP] = [0; LBUF_CAP];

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

fn lower(c: u8) -> u8 {
    if c.is_ascii_uppercase() {
        c + 32
    } else {
        c
    }
}

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn join2(dir: &[u8], name: &[u8], buf: &mut [u8]) -> usize {
    let dir = strip0(dir);
    let mut n = dir.len().min(buf.len() - 1);
    buf[..n].copy_from_slice(&dir[..n]);
    if n > 0 && buf[n - 1] != b'/' && n < buf.len() - 1 {
        buf[n] = b'/';
        n += 1;
    }
    let take = name.len().min(buf.len() - 1 - n);
    buf[n..n + take].copy_from_slice(&name[..take]);
    n += take;
    buf[n] = 0;
    n
}

fn is_dash(path: &[u8]) -> bool {
    path.len() >= 1 && path[0] == b'-' && (path.len() == 1 || path[1] == 0)
}

fn wc_stream(path: &[u8]) -> (i64, i64, i64, Option<Errno>) {
    let mut lines = 0i64;
    let mut words = 0i64;
    let mut bytes = 0i64;
    let mut in_word = false;
    let mut buf = [0u8; READBUF];
    let mut bump = |c: u8| {
        bytes += 1;
        if c == b'\n' {
            lines += 1;
        }
        if is_space(c) {
            in_word = false;
        } else if !in_word {
            words += 1;
            in_word = true;
        }
    };
    if is_dash(path) {
        loop {
            match io::read(io::STDIN, &mut buf) {
                Ok(0) => return (lines, words, bytes, None),
                Ok(k) => {
                    for &c in &buf[..k] {
                        bump(c);
                    }
                }
                Err(e) if e.0 == 4 => continue,
                Err(e) => return (lines, words, bytes, Some(e)),
            }
        }
    }
    let fd = match io::open(path, io::O_RDONLY, 0) {
        Ok(f) => f,
        Err(e) => return (0, 0, 0, Some(e)),
    };
    let mut bad = None;
    loop {
        match io::read(fd, &mut buf) {
            Ok(0) => break,
            Ok(k) => {
                for &c in &buf[..k] {
                    bump(c);
                }
            }
            Err(e) if e.0 == 4 => continue,
            Err(e) => {
                bad = Some(e);
                break;
            }
        }
    }
    let _ = io::close(fd);
    (lines, words, bytes, bad)
}

fn wc_print(l: i64, w: i64, c: i64, lo: bool, wo: bool, co: bool, name: &[u8]) {
    let mut first_n = true;
    if lo {
        write_pad(l, 7);
        first_n = false;
    }
    if wo {
        if !first_n {
            out(&[b' ']);
        }
        write_pad(w, 7);
        first_n = false;
    }
    if co {
        if !first_n {
            out(&[b' ']);
        }
        write_pad(c, 7);
    }
    if !name.is_empty() {
        out(&[b' ']);
        out(name);
    }
    out(b"\n");
}

fn wc(args: &Args, first: usize) -> i32 {
    let mut lo = false;
    let mut wo = false;
    let mut co = false;
    let mut npath = 0usize;
    let argc = args.argc();
    let mut i = first;
    while i < argc {
        let a = unsafe { args.arg(i) }.unwrap_or(b"");
        if a.len() > 1 && a[0] == b'-' && a[1..].iter().all(|&c| matches!(c, b'l' | b'w' | b'c')) {
            for &c in &a[1..] {
                match c {
                    b'l' => lo = true,
                    b'w' => wo = true,
                    _ => co = true,
                }
            }
        } else {
            npath += 1;
        }
        i += 1;
    }
    if !lo && !wo && !co {
        lo = true;
        wo = true;
        co = true;
    }
    let multi = npath > 1;
    let mut tl = 0i64;
    let mut tw = 0i64;
    let mut tc = 0i64;
    let mut rc = 0;
    let mut i = first;
    while i < argc {
        let path = unsafe { args.arg(i) }.unwrap_or(b"");
        if path.len() > 1 && path[0] == b'-' && path[1..].iter().all(|&c| matches!(c, b'l' | b'w' | b'c')) {
            i += 1;
            continue;
        }
        let (l, w, c, bad) = wc_stream(path);
        if let Some(e) = bad {
            err_msg(b"wc", path, e);
            rc = 1;
        }
        let nm = if is_dash(path) {
            b""
        } else {
            strip0(path)
        };
        tl += l;
        tw += w;
        tc += c;
        wc_print(l, w, c, lo, wo, co, nm);
        i += 1;
    }
    if multi {
        wc_print(tl, tw, tc, lo, wo, co, b"total");
    }
    if npath == 0 {
        let (l, w, c, bad) = wc_stream(b"-\0");
        if let Some(e) = bad {
            err_msg(b"wc", b"stdin", e);
            rc = 1;
        }
        wc_print(l, w, c, lo, wo, co, b"");
    }
    rc
}

fn head(args: &Args, first: usize) -> i32 {
    let argc = args.argc();
    let mut n = 10i64;
    let mut npath = 0usize;
    let mut i = first;
    while i < argc {
        let a = unsafe { args.arg(i) }.unwrap_or(b"");
        if eq(a, b"-n") {
            i += 1;
            if i < argc {
                n = parse_num(strip0(unsafe { args.arg(i) }.unwrap_or(b""))).max(0);
            }
        } else if a.len() > 1 && a[0] == b'-' && a[1..].iter().all(|&c| c.is_ascii_digit()) {
            n = parse_num(&a[1..]).max(0);
        } else {
            npath += 1;
        }
        i += 1;
    }
    let mut rc = 0;
    let mut i = first;
    while i < argc {
        let path = unsafe { args.arg(i) }.unwrap_or(b"");
        if eq(path, b"-n") || (path.len() > 1 && path[0] == b'-' && path[1..].iter().all(|&c| c.is_ascii_digit())) {
            if eq(path, b"-n") {
                i += 1;
            }
            i += 1;
            continue;
        }
        if let Err(e) = head_stream(path, n) {
            err_msg(b"head", path, e);
            rc = 1;
        }
        i += 1;
    }
    if npath == 0 {
        if let Err(e) = head_stream(b"-\0", n) {
            err_msg(b"head", b"stdin", e);
            rc = 1;
        }
    }
    rc
}

fn head_stream(path: &[u8], n: i64) -> Result<(), Errno> {
    let own = !is_dash(path);
    let fd = if own {
        io::open(path, io::O_RDONLY, 0)?
    } else {
        io::STDIN
    };
    if n <= 0 {
        if own {
            let _ = io::close(fd);
        }
        return Ok(());
    }
    let mut buf = [0u8; READBUF];
    let mut left = n;
    let mut done = false;
    let mut bad = None;
    while !done && bad.is_none() {
        match io::read(fd, &mut buf) {
            Ok(0) => break,
            Ok(k) => {
                let mut seen = 0i64;
                let mut cut = k;
                for j in 0..k {
                    if buf[j] == b'\n' {
                        seen += 1;
                        if seen == left {
                            cut = j + 1;
                            done = true;
                            break;
                        }
                    }
                }
                if io::write(io::STDOUT, &buf[..cut]).is_err() {
                    break;
                }
                left -= seen;
            }
            Err(e) if e.0 == 4 => continue,
            Err(e) => bad = Some(e),
        }
    }
    if own {
        let _ = io::close(fd);
    }
    match bad {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn tail(args: &Args, first: usize) -> i32 {
    let argc = args.argc();
    let mut n = 10i64;
    let mut npath = 0usize;
    let mut i = first;
    while i < argc {
        let a = unsafe { args.arg(i) }.unwrap_or(b"");
        if eq(a, b"-n") {
            i += 1;
            if i < argc {
                n = parse_num(strip0(unsafe { args.arg(i) }.unwrap_or(b""))).max(0);
            }
        } else if a.len() > 1 && a[0] == b'-' && a[1..].iter().all(|&c| c.is_ascii_digit()) {
            n = parse_num(&a[1..]).max(0);
        } else {
            npath += 1;
        }
        i += 1;
    }
    let mut rc = 0;
    let mut i = first;
    while i < argc {
        let path = unsafe { args.arg(i) }.unwrap_or(b"");
        if eq(path, b"-n") || (path.len() > 1 && path[0] == b'-' && path[1..].iter().all(|&c| c.is_ascii_digit())) {
            if eq(path, b"-n") {
                i += 1;
            }
            i += 1;
            continue;
        }
        if let Err(e) = tail_stream(path, n) {
            err_msg(b"tail", path, e);
            rc = 1;
        }
        i += 1;
    }
    if npath == 0 {
        if let Err(e) = tail_stream(b"-\0", n) {
            err_msg(b"tail", b"stdin", e);
            rc = 1;
        }
    }
    rc
}

fn tail_stream(path: &[u8], n: i64) -> Result<(), Errno> {
    let own = !is_dash(path);
    let fd = if own {
        io::open(path, io::O_RDONLY, 0)?
    } else {
        io::STDIN
    };
    let tb: &mut [u8] = unsafe { core::slice::from_raw_parts_mut(addr_of_mut!(TAILBUF) as *mut u8, TAIL_CAP) };
    let mut total = 0usize;
    let mut rbuf = [0u8; READBUF];
    let mut bad = None;
    loop {
        match io::read(fd, &mut rbuf) {
            Ok(0) => break,
            Ok(k) => {
                for j in 0..k {
                    tb[total % TAIL_CAP] = rbuf[j];
                    total += 1;
                }
            }
            Err(e) if e.0 == 4 => continue,
            Err(e) => {
                bad = Some(e);
                break;
            }
        }
    }
    if own {
        let _ = io::close(fd);
    }
    if let Some(e) = bad {
        return Err(e);
    }
    if total == 0 || n <= 0 {
        return Ok(());
    }
    let keep = total.min(TAIL_CAP);
    let mut nl = 0i64;
    let mut trail = false;
    for j in 0..keep {
        let idx = if total <= TAIL_CAP { j } else { (total - keep + j) % TAIL_CAP };
        if tb[idx] == b'\n' {
            nl += 1;
        }
    }
    if keep > 0 && tb[(total - 1) % TAIL_CAP] == b'\n' {
        trail = true;
    }
    let lines = nl + if trail { 0 } else { 1 };
    let skip = lines - n;
    let mut start = 0usize;
    if skip > 0 {
        let mut seen = 0i64;
        for j in 0..keep {
            let idx = if total <= TAIL_CAP { j } else { (total - keep + j) % TAIL_CAP };
            if tb[idx] == b'\n' {
                seen += 1;
                if seen == skip {
                    start = j + 1;
                    break;
                }
            }
        }
        if seen < skip {
            start = 0;
        }
    }
    let mut obuf = [0u8; READBUF];
    let mut on = 0usize;
    for j in start..keep {
        let idx = if total <= TAIL_CAP { j } else { (total - keep + j) % TAIL_CAP };
        obuf[on] = tb[idx];
        on += 1;
        if on == obuf.len() {
            let _ = io::write(io::STDOUT, &obuf[..on]);
            on = 0;
        }
    }
    if on > 0 {
        let _ = io::write(io::STDOUT, &obuf[..on]);
    }
    Ok(())
}

fn contains_from(line: &[u8], pat: &[u8], ci: bool) -> bool {
    if pat.is_empty() {
        return true;
    }
    if line.len() < pat.len() {
        return false;
    }
    for i in 0..=line.len() - pat.len() {
        let mut ok = true;
        for j in 0..pat.len() {
            let a = if ci { lower(line[i + j]) } else { line[i + j] };
            if a != pat[j] {
                ok = false;
                break;
            }
        }
        if ok {
            return true;
        }
    }
    false
}

fn grep_emit(line: &[u8], no: i64, pat: &[u8], ign: bool, inv: bool, num: bool, cnt: bool, quiet: bool, multi: bool, own: bool, path: &[u8], matches: &mut i64) -> bool {
    let hit = contains_from(line, pat, ign) != inv;
    if hit {
        *matches += 1;
        if !cnt && !quiet {
            if multi && own {
                out(strip0(path));
                out(b":");
            }
            if num {
                write_num(no as u64);
                out(b":");
            }
            out(line);
            out(b"\n");
        }
    }
    hit && quiet
}

fn grep_input(fd: io::Fd, path: &[u8], own: bool, pat: &[u8], ign: bool, inv: bool, num: bool, cnt: bool, quiet: bool, multi: bool) -> (i64, Option<Errno>) {
    let lbuf: &mut [u8] = unsafe { core::slice::from_raw_parts_mut(addr_of_mut!(LBUF) as *mut u8, LBUF_CAP) };
    let mut matches = 0i64;
    let mut lineno = 0i64;
    let mut llen = 0usize;
    let mut stop = false;
    let mut rbuf = [0u8; READBUF];
    let mut bad = None;
    while !stop && bad.is_none() {
        match io::read(fd, &mut rbuf) {
            Ok(0) => break,
            Ok(k) => {
                for &b in &rbuf[..k] {
                    if b == b'\n' {
                        lineno += 1;
                        if grep_emit(&lbuf[..llen], lineno, pat, ign, inv, num, cnt, quiet, multi, own, path, &mut matches) {
                            stop = true;
                            llen = 0;
                            break;
                        }
                        llen = 0;
                    } else if llen + 1 < lbuf.len() {
                        lbuf[llen] = b;
                        llen += 1;
                    } else {
                        lineno += 1;
                        if grep_emit(&lbuf[..llen], lineno, pat, ign, inv, num, cnt, quiet, multi, own, path, &mut matches) {
                            stop = true;
                            llen = 0;
                            break;
                        }
                        llen = 0;
                        lbuf[llen] = b;
                        llen = 1;
                    }
                }
            }
            Err(e) if e.0 == 4 => continue,
            Err(e) => {
                bad = Some(e);
                break;
            }
        }
    }
    if bad.is_none() && !stop && llen > 0 {
        lineno += 1;
        grep_emit(&lbuf[..llen], lineno, pat, ign, inv, num, cnt, quiet, multi, own, path, &mut matches);
    }
    (matches, bad)
}

fn grep(args: &Args, first: usize) -> i32 {
    let mut ign = false;
    let mut inv = false;
    let mut num = false;
    let mut cnt = false;
    let mut quiet = false;
    let mut pat: Option<&'static [u8]> = None;
    let mut pat_idx = 0usize;
    let mut npath = 0usize;
    let argc = args.argc();
    let mut i = first;
    while i < argc {
        let a = unsafe { args.arg(i) }.unwrap_or(b"");
        if eq(a, b"-e") {
            i += 1;
            if pat.is_none() {
                pat = unsafe { args.arg(i) };
            }
            i += 1;
            continue;
        }
        if pat.is_none() && a.len() > 1 && a[0] == b'-' && a[1..].iter().all(|&c| matches!(c, b'i' | b'v' | b'n' | b'c' | b'q')) {
            for &c in &a[1..] {
                match c {
                    b'i' => ign = true,
                    b'v' => inv = true,
                    b'n' => num = true,
                    b'c' => cnt = true,
                    _ => quiet = true,
                }
            }
            i += 1;
            continue;
        }
        if pat.is_none() {
            pat = unsafe { args.arg(i) };
            pat_idx = i;
        } else {
            npath += 1;
        }
        i += 1;
    }
    let pat = match pat {
        Some(p) => strip0(p),
        None => {
            err_out(b"apis: grep: no pattern\n");
            return 2;
        }
    };
    let multi = npath > 1;
    let mut rc = 0;
    let mut matched_any = false;
    let mut i = first;
    while i < argc {
        let path = unsafe { args.arg(i) }.unwrap_or(b"");
        let is_flag = eq(path, b"-e")
            || (path.len() > 1 && path[0] == b'-' && path[1..].iter().all(|&c| matches!(c, b'i' | b'v' | b'n' | b'c' | b'q')));
        if is_flag || i == pat_idx {
            if eq(path, b"-e") {
                i += 1;
            }
            i += 1;
            continue;
        }
        let own = !is_dash(path);
        let fd = if own {
            match io::open(path, io::O_RDONLY, 0) {
                Ok(f) => f,
                Err(e) => {
                    err_msg(b"grep", path, e);
                    rc = 2;
                    i += 1;
                    continue;
                }
            }
        } else {
            io::STDIN
        };
        let (matches, bad) = grep_input(fd, path, own, pat, ign, inv, num, cnt, quiet, multi);
        if own {
            let _ = io::close(fd);
        }
        if let Some(e) = bad {
            err_msg(b"grep", path, e);
            rc = 2;
        }
        if matches > 0 {
            matched_any = true;
        }
        if cnt && bad.is_none() {
            if multi && own {
                out(strip0(path));
                out(b":");
            }
            write_num(matches as u64);
            out(b"\n");
        }
        i += 1;
    }
    if rc == 0 && !matched_any {
        rc = 1;
    }
    rc
}

fn mkdir_cmd(args: &Args, first: usize) -> i32 {
    let mut parents = false;
    let mut rc = 0;
    let argc = args.argc();
    let mut i = first;
    while i < argc {
        let a = unsafe { args.arg(i) }.unwrap_or(b"");
        if eq(a, b"-p") {
            parents = true;
            i += 1;
            continue;
        }
        let mut buf = [0u8; 1024];
        let p = strip0(a);
        if p.len() >= buf.len() - 1 {
            err_out(b"apis: mkdir: path too long\n");
            rc = 1;
            i += 1;
            continue;
        }
        buf[..p.len()].copy_from_slice(p);
        let len = p.len();
        if !parents {
            match fs::mkdir(&buf[..len + 1], 0o755) {
                Ok(_) => {}
                Err(e) => {
                    err_msg(b"mkdir", &buf[..len], e);
                    rc = 1;
                }
            }
        } else {
            let mut j = 1usize;
            while j <= len {
                if j == len || buf[j] == b'/' {
                    let save = buf[j];
                    buf[j] = 0;
                    if j > 0 {
                        match fs::mkdir(&buf[..j + 1], 0o755) {
                            Ok(_) => {}
                            Err(e) if e.0 == 17 => {}
                            Err(e) => {
                                err_msg(b"mkdir", &buf[..j], e);
                                rc = 1;
                            }
                        }
                    }
                    buf[j] = save;
                }
                j += 1;
            }
        }
        i += 1;
    }
    rc
}

fn touch_cmd(args: &Args, first: usize) -> i32 {
    let mut rc = 0;
    let argc = args.argc();
    let mut i = first;
    while i < argc {
        let path = unsafe { args.arg(i) }.unwrap_or(b"");
        match io::open(path, io::O_WRONLY | io::O_CREAT, 0o644) {
            Ok(fd) => {
                let _ = io::close(fd);
            }
            Err(e) => {
                err_msg(b"touch", path, e);
                rc = 1;
                i += 1;
                continue;
            }
        }
        if let Err(e) = stat::utimes_now(path) {
            err_msg(b"touch", path, e);
            rc = 1;
        }
        i += 1;
    }
    rc
}

fn rm(args: &Args, first: usize) -> i32 {
    let mut rec = false;
    let mut force = false;
    let mut rc = 0;
    let argc = args.argc();
    let mut i = first;
    while i < argc {
        let a = unsafe { args.arg(i) }.unwrap_or(b"");
        if a.len() > 1 && a[0] == b'-' && a[1..].iter().all(|&c| matches!(c, b'r' | b'R' | b'f')) {
            for &c in &a[1..] {
                match c {
                    b'f' => force = true,
                    _ => rec = true,
                }
            }
            i += 1;
            continue;
        }
        rm_one(a, rec, force, &mut rc);
        i += 1;
    }
    rc
}

fn rm_one(path: &[u8], rec: bool, force: bool, rc: &mut i32) {
    let st = match stat::stat(path) {
        Ok(st) => st,
        Err(e) => {
            if !(force && e.0 == 2) {
                err_msg(b"rm", path, e);
                *rc = 1;
            }
            return;
        }
    };
    if st.is_dir() {
        if !rec {
            err_out(b"apis: rm: ");
            err_out(strip0(path));
            err_out(b": is a directory\n");
            *rc = 1;
            return;
        }
        rm_dir(path, rc);
        match fs::rmdir(path) {
            Ok(_) => {}
            Err(e) => {
                if !(force && e.0 == 2) {
                    err_msg(b"rm", path, e);
                    *rc = 1;
                }
            }
        }
    } else {
        match fs::unlink(path) {
            Ok(_) => {}
            Err(e) => {
                if !(force && e.0 == 2) {
                    err_msg(b"rm", path, e);
                    *rc = 1;
                }
            }
        }
    }
}

fn rm_dir(dir: &[u8], rc: &mut i32) {
    let mut dbuf = [0u8; 8192];
    let fd = match io::open(dir, io::O_RDONLY, 0) {
        Ok(f) => f,
        Err(_) => {
            *rc = 1;
            return;
        }
    };
    loop {
        match io::getdents64(fd, &mut dbuf) {
            Ok(0) => break,
            Ok(n) => {
                for d in io::Dirents::new(&dbuf[..n]) {
                    if eq(d.name, b".") || eq(d.name, b"..") {
                        continue;
                    }
                    let mut full = [0u8; 1024];
                    let fl = join2(dir, d.name, &mut full);
                    rm_one(&full[..fl + 1], true, false, rc);
                }
            }
            Err(e) if e.0 == 4 => continue,
            Err(_) => {
                *rc = 1;
                break;
            }
        }
    }
    let _ = io::close(fd);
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

fn cp_file(src: &[u8], dst: &[u8]) -> Result<(), Errno> {
    let st = stat::stat(src)?;
    let sfd = io::open(src, io::O_RDONLY, 0)?;
    let dfd = match io::open(dst, io::O_WRONLY | io::O_CREAT | io::O_TRUNC, st.mode_bits() & 0o777) {
        Ok(f) => f,
        Err(e) => {
            let _ = io::close(sfd);
            return Err(e);
        }
    };
    let mut buf = [0u8; READBUF];
    let mut bad = None;
    loop {
        match io::read(sfd, &mut buf) {
            Ok(0) => break,
            Ok(k) => match io::write(dfd, &buf[..k]) {
                Ok(w) if w == k => {}
                Ok(_) => {
                    bad = Some(Errno(5));
                    break;
                }
                Err(e) if e.0 == 4 => continue,
                Err(e) => {
                    bad = Some(e);
                    break;
                }
            },
            Err(e) if e.0 == 4 => continue,
            Err(e) => {
                bad = Some(e);
                break;
            }
        }
    }
    let _ = io::close(sfd);
    let _ = io::close(dfd);
    match bad {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn cp_dir(src: &[u8], dst: &[u8], rc: &mut i32) {
    match fs::mkdir(dst, 0o755) {
        Ok(_) => {}
        Err(e) if e.0 == 17 => {}
        Err(e) => {
            err_msg(b"cp", dst, e);
            *rc = 1;
            return;
        }
    }
    let mut dbuf = [0u8; 8192];
    let fd = match io::open(src, io::O_RDONLY, 0) {
        Ok(f) => f,
        Err(_) => {
            *rc = 1;
            return;
        }
    };
    loop {
        match io::getdents64(fd, &mut dbuf) {
            Ok(0) => break,
            Ok(n) => {
                for d in io::Dirents::new(&dbuf[..n]) {
                    if eq(d.name, b".") || eq(d.name, b"..") {
                        continue;
                    }
                    let mut sbuf = [0u8; 1024];
                    let mut tbuf = [0u8; 1024];
                    let sl = join2(src, d.name, &mut sbuf);
                    let dl = join2(dst, d.name, &mut tbuf);
                    match stat::stat(&sbuf[..sl + 1]) {
                        Ok(st) => {
                            if st.is_dir() {
                                cp_dir(&sbuf[..sl + 1], &tbuf[..dl + 1], rc);
                            } else if let Err(e) = cp_file(&sbuf[..sl + 1], &tbuf[..dl + 1]) {
                                err_msg(b"cp", &sbuf[..sl], e);
                                *rc = 1;
                            }
                        }
                        Err(e) => {
                            err_msg(b"cp", &sbuf[..sl], e);
                            *rc = 1;
                        }
                    }
                }
            }
            Err(e) if e.0 == 4 => continue,
            Err(_) => {
                *rc = 1;
                break;
            }
        }
    }
    let _ = io::close(fd);
}

fn cp(args: &Args, first: usize) -> i32 {
    let mut rec = false;
    let mut nsrc = 0usize;
    let mut dst_idx = 0usize;
    let argc = args.argc();
    let mut i = first;
    while i < argc {
        let a = unsafe { args.arg(i) }.unwrap_or(b"");
        if a.len() > 1 && a[0] == b'-' && a[1..].iter().all(|&c| matches!(c, b'r' | b'R')) {
            rec = true;
        } else {
            nsrc += 1;
            dst_idx = i;
        }
        i += 1;
    }
    if nsrc < 2 {
        err_out(b"apis: cp: need source and target\n");
        return 1;
    }
    let dst = unsafe { args.arg(dst_idx) }.unwrap_or(b"");
    let dst_is_dir = match stat::stat(dst) {
        Ok(st) => st.is_dir(),
        Err(_) => false,
    };
    let mut rc = 0;
    if nsrc - 1 > 1 && !dst_is_dir {
        err_out(b"apis: cp: target is not a directory\n");
        return 1;
    }
    let mut i = first;
    while i < argc {
        let src = unsafe { args.arg(i) }.unwrap_or(b"");
        if src.len() > 1 && src[0] == b'-' && src[1..].iter().all(|&c| matches!(c, b'r' | b'R')) || i == dst_idx {
            i += 1;
            continue;
        }
        let st = match stat::stat(src) {
            Ok(st) => st,
            Err(e) => {
                err_msg(b"cp", src, e);
                rc = 1;
                i += 1;
                continue;
            }
        };
        let mut tbuf = [0u8; 1024];
        let target: &[u8] = if dst_is_dir {
            let tl = join2(dst, basename(strip0(src)), &mut tbuf);
            &tbuf[..tl + 1]
        } else {
            dst
        };
        if st.is_dir() {
            if !rec {
                err_out(b"apis: cp: ");
                err_out(strip0(src));
                err_out(b": is a directory\n");
                rc = 1;
            } else {
                cp_dir(src, target, &mut rc);
            }
        } else if let Err(e) = cp_file(src, target) {
            err_msg(b"cp", src, e);
            rc = 1;
        }
        i += 1;
    }
    rc
}

fn mv(args: &Args, first: usize) -> i32 {
    let mut nsrc = 0usize;
    let mut dst_idx = 0usize;
    let argc = args.argc();
    let mut i = first;
    while i < argc {
        let a = unsafe { args.arg(i) }.unwrap_or(b"");
        if eq(a, b"-f") {
            i += 1;
            continue;
        }
        nsrc += 1;
        dst_idx = i;
        i += 1;
    }
    if nsrc < 2 {
        err_out(b"apis: mv: need source and target\n");
        return 1;
    }
    let dst = unsafe { args.arg(dst_idx) }.unwrap_or(b"");
    let dst_is_dir = match stat::stat(dst) {
        Ok(st) => st.is_dir(),
        Err(_) => false,
    };
    let mut rc = 0;
    if nsrc - 1 > 1 && !dst_is_dir {
        err_out(b"apis: mv: target is not a directory\n");
        return 1;
    }
    let mut i = first;
    while i < argc {
        let src = unsafe { args.arg(i) }.unwrap_or(b"");
        if eq(src, b"-f") || i == dst_idx {
            i += 1;
            continue;
        }
        let mut tbuf = [0u8; 1024];
        let target: &[u8] = if dst_is_dir {
            let tl = join2(dst, basename(strip0(src)), &mut tbuf);
            &tbuf[..tl + 1]
        } else {
            dst
        };
        match fs::rename(src, target) {
            Ok(_) => {}
            Err(e) => {
                err_msg(b"mv", src, e);
                rc = 1;
            }
        }
        i += 1;
    }
    rc
}

fn sync_cmd() -> i32 {
    match fs::sync() {
        Ok(()) => 0,
        Err(e) => {
            err_out(b"apis: sync: ");
            err_out(e.name().as_bytes());
            err_out(b"\n");
            1
        }
    }
}

fn memval(s: &[u8], key: &[u8]) -> Option<i64> {
    let mut i = 0usize;
    while i < s.len() {
        let e = s[i..].iter().position(|&c| c == b'\n').map(|p| i + p).unwrap_or(s.len());
        let line = &s[i..e];
        if line.starts_with(key) && line.len() > key.len() && line[key.len()] == b':' {
            let mut j = key.len() + 1;
            while j < line.len() && line[j] == b' ' {
                j += 1;
            }
            return Some(parse_num(&line[j..]));
        }
        i = e + 1;
    }
    None
}

fn free_cmd() -> i32 {
    let mut buf = [0u8; 4096];
    let s = match read_file(b"/proc/meminfo\0", &mut buf) {
        Ok(n) => &buf[..n],
        Err(e) => {
            err_msg(b"free", b"/proc/meminfo\0", e);
            return 1;
        }
    };
    let tot = memval(s, b"MemTotal").unwrap_or(0);
    let fre = memval(s, b"MemFree").unwrap_or(0);
    let avl = memval(s, b"MemAvailable").filter(|&v| v > 0).unwrap_or(fre);
    let used = tot - fre;
    out(b"           total        used        free   available\n");
    out(b"Mem:");
    write_pad(tot, 12);
    write_pad(used, 12);
    write_pad(fre, 12);
    write_pad(avl, 12);
    out(b"\n");
    if let Some(st) = memval(s, b"SwapTotal") {
        let sf = memval(s, b"SwapFree").unwrap_or(0);
        out(b"Swap:");
        write_pad(st, 12);
        write_pad(st - sf, 12);
        write_pad(sf, 12);
        out(b"\n");
    }
    0
}

fn print_load(tok: &[u8]) {
    let dot = tok.iter().position(|&c| c == b'.');
    match dot {
        Some(d) => {
            write_num(parse_num(&tok[..d]) as u64);
            out(&[b'.']);
            let fr = &tok[d + 1..];
            if fr.len() >= 2 {
                out(&fr[..2]);
            } else if fr.len() == 1 {
                out(&[b'0', fr[0]]);
            } else {
                out(b"00");
            }
        }
        None => {
            write_num(parse_num(tok) as u64);
            out(b".00");
        }
    }
}

fn uptime_cmd() -> i32 {
    let mut buf = [0u8; 256];
    let n = match read_file(b"/proc/uptime\0", &mut buf) {
        Ok(n) => n,
        Err(e) => {
            err_msg(b"uptime", b"/proc/uptime\0", e);
            return 1;
        }
    };
    let s = &buf[..n];
    let sp = s.iter().position(|&c| c == b' ').unwrap_or(s.len());
    let tok = &s[..sp];
    let (isec, _) = match tok.iter().position(|&c| c == b'.') {
        Some(d) => (parse_num(&tok[..d]), parse_num(&tok[d + 1..])),
        None => (parse_num(tok), 0i64),
    };
    match time::clock_gettime(0) {
        Ok(ts) => {
            let day = ts.sec.rem_euclid(86400);
            write_pad(day / 3600, 2);
            out(&[b':']);
            write_pad((day % 3600) / 60, 2);
            out(&[b':']);
            write_pad(day % 60, 2);
        }
        Err(_) => out(b" ??:??:??"),
    }
    out(b" up ");
    let days = isec / 86400;
    let rem = isec % 86400;
    let h = rem / 3600;
    let m = (rem % 3600) / 60;
    if days > 0 {
        write_num(days as u64);
        out(if days == 1 { b" day, " } else { b" days, " });
        write_num(h as u64);
        out(&[b':']);
        write_pad(m, 2);
    } else if h > 0 {
        write_num(h as u64);
        out(&[b':']);
        write_pad(m, 2);
    } else {
        write_num(m as u64);
        out(b" min");
    }
    out(b", load average:");
    let mut lbuf = [0u8; 256];
    if let Ok(ln) = read_file(b"/proc/loadavg\0", &mut lbuf) {
        let ls = &lbuf[..ln];
        let mut start = 0usize;
        let mut k = 0usize;
        while k < 3 {
            let e = ls[start..].iter().position(|&c| c == b' ').map(|p| start + p).unwrap_or(ls.len());
            if k > 0 {
                out(&[b',']);
            }
            out(&[b' ']);
            print_load(&ls[start..e]);
            start = e + 1;
            k += 1;
        }
    } else {
        out(b" 0.00, 0.00, 0.00");
    }
    out(b"\n");
    0
}

fn version() -> i32 {
    out(b"apis ");
    out(VERSION.as_bytes());
    out(b" (silex)\n");
    0
}

fn usage() -> i32 {
    err_out(b"apis: cat, cp, echo, env, free, grep, head, ls, mkdir, mv, ps, poweroff, reboot, rm, sync, tail, touch, uptime, version, wc\n");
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
    } else if eq(name, b"cp") {
        cp(&args, first)
    } else if eq(name, b"echo") {
        echo(&args, first)
    } else if eq(name, b"env") {
        env_cmd(&args, first)
    } else if eq(name, b"free") {
        free_cmd()
    } else if eq(name, b"grep") {
        grep(&args, first)
    } else if eq(name, b"head") {
        head(&args, first)
    } else if eq(name, b"ls") {
        ls(&args, first)
    } else if eq(name, b"mkdir") {
        mkdir_cmd(&args, first)
    } else if eq(name, b"mv") {
        mv(&args, first)
    } else if eq(name, b"ps") {
        ps()
    } else if eq(name, b"poweroff") {
        poweroff()
    } else if eq(name, b"reboot") {
        do_reboot()
    } else if eq(name, b"rm") {
        rm(&args, first)
    } else if eq(name, b"sync") {
        sync_cmd()
    } else if eq(name, b"tail") {
        tail(&args, first)
    } else if eq(name, b"touch") {
        touch_cmd(&args, first)
    } else if eq(name, b"uptime") {
        uptime_cmd()
    } else if eq(name, b"wc") {
        wc(&args, first)
    } else if eq(name, b"version") {
        version()
    } else {
        usage()
    };
    process::exit(code & 0xff)
}
