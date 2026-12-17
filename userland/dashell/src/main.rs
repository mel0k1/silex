#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;
use core::ptr::{addr_of, addr_of_mut};
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use kurogane::env::Args;
use kurogane::fs;
use kurogane::io::{self, Fd};
use kurogane::process;
use kurogane::signal::{self, SigAction};
use kurogane::stat;
use kurogane::termios;

const VERSION: &str = env!("CARGO_PKG_VERSION");

const LINE_MAX: usize = 1024;
const TOKBUF_MAX: usize = 2048;
const ARG_MAX: usize = 2048;
const PATH_MAX: usize = 512;
const TOK_MAX: usize = 96;
const STAGE_MAX: usize = 16;
const WORDS_MAX: usize = 40;
const ENV_MAX: usize = 256;
const ENT_MAX: usize = 512;
const HIST_MAX: usize = 32;
const PEND_MAX: usize = 128;
const BUILTINS: [&[u8]; 13] = [
    b"cd",
    b"pwd",
    b"echo",
    b"exit",
    b"env",
    b"export",
    b"version",
    b"test",
    b"[",
    b"jobs",
    b"fg",
    b"bg",
    b"wait",
];
const WNOHANG: i32 = 1;
const WUNTRACED: i32 = 2;
const WCONTINUED: i32 = 8;
const JOB_MAX: usize = 8;
const JOB_CMD_MAX: usize = 48;
const JS_RUN: u8 = 1;
const JS_STOP: u8 = 2;
const JS_DONE: u8 = 3;
const CAND_MAX: usize = 48;
const CAND_NAME_MAX: usize = 64;

global_asm!(
    ".globl _start",
    "_start:",
    "mov [{init_rsp}], rsp",
    "call {rust_main}",
    init_rsp = sym INIT_RSP,
    rust_main = sym rust_main,
);

static INIT_RSP: AtomicUsize = AtomicUsize::new(0);
static LAST_STATUS: AtomicI32 = AtomicI32::new(0);
static SIGINT_FLAG: AtomicBool = AtomicBool::new(false);
static MAIN_PID: AtomicU32 = AtomicU32::new(0);
static RAW_ON: AtomicBool = AtomicBool::new(false);
static TTY_SAVED: AtomicBool = AtomicBool::new(false);
static mut SAVED_T: Option<termios::Termios> = None;
static mut ED: Editor = Editor::new();
static mut PATHS_BUF: [u8; 512] = [0; 512];
static mut PATHS_OFF: [u32; 16] = [0; 16];
static mut PATHS_LEN: [u16; 16] = [0; 16];
const HD_DELIM_MAX: usize = 64;
const HD_BODY_MAX: usize = 4096;
static mut HD_STATE: u8 = 0;
static mut HD_DELIM: [u8; HD_DELIM_MAX] = [0; HD_DELIM_MAX];
static mut HD_DLEN: usize = 0;
static mut HD_BODY: [u8; HD_BODY_MAX] = [0; HD_BODY_MAX];
static mut HD_BLEN: usize = 0;
static mut HD_SEG: [u8; LINE_MAX] = [0; LINE_MAX];
static mut HD_SLEN: usize = 0;
static mut PATHS_N: usize = 0;
static INTERACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
struct Job {
    jid: i32,
    pid: i32,
    state: u8,
    cmd: [u8; JOB_CMD_MAX],
    clen: usize,
}

impl Job {
    const fn new() -> Job {
        Job {
            jid: 0,
            pid: 0,
            state: 0,
            cmd: [0; JOB_CMD_MAX],
            clen: 0,
        }
    }
}

static mut JOBS: [Job; JOB_MAX] = [Job::new(); JOB_MAX];

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    tty_restore();
    process::exit(101)
}

fn out(b: &[u8]) {
    let _ = io::write(io::STDOUT, b);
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

#[derive(Clone, Copy, PartialEq)]
enum K {
    Word,
    Pipe,
    Lt,
    Gt,
    GtGt,
    Semi,
    Amp,
    AndAnd,
    OrOr,
    Hd,
}

struct Toks {
    k: [K; TOK_MAX],
    s: [u16; TOK_MAX],
    l: [u16; TOK_MAX],
    n: usize,
    tb_len: usize,
    cur: Option<usize>,
}

impl Toks {
    fn new() -> Toks {
        Toks {
            k: [K::Word; TOK_MAX],
            s: [0; TOK_MAX],
            l: [0; TOK_MAX],
            n: 0,
            tb_len: 0,
            cur: None,
        }
    }

    fn flush_word(&mut self, tb: &mut [u8]) {
        if let Some(st) = self.cur.take() {
            if self.n < TOK_MAX {
                self.k[self.n] = K::Word;
                self.s[self.n] = st as u16;
                self.l[self.n] = (self.tb_len - st) as u16;
                self.n += 1;
            }
            if self.tb_len < tb.len() {
                tb[self.tb_len] = 0;
                self.tb_len += 1;
            }
        }
    }

    fn add_byte(&mut self, tb: &mut [u8], c: u8) -> bool {
        if self.tb_len >= tb.len() {
            return false;
        }
        if self.cur.is_none() {
            if self.n >= TOK_MAX {
                return false;
            }
            self.cur = Some(self.tb_len);
        }
        tb[self.tb_len] = c;
        self.tb_len += 1;
        true
    }

    fn add_status(&mut self, tb: &mut [u8], code: i32) -> bool {
        let mut d = [0u8; 20];
        let s = dec(code.max(0) as u64, &mut d);
        for &c in s {
            if !self.add_byte(tb, c) {
                return false;
            }
        }
        true
    }

    fn push_op(&mut self, k: K, tb: &mut [u8]) {
        self.flush_word(tb);
        if self.n < TOK_MAX {
            self.k[self.n] = k;
            self.n += 1;
        }
    }

    fn word<'a>(&self, i: usize, tb: &'a [u8]) -> &'a [u8] {
        let s = self.s[i] as usize;
        let l = self.l[i] as usize;
        &tb[s..s + l]
    }
}

fn tokenize(line: &[u8], tb: &mut [u8], env: &Env) -> Toks {
    let mut t = Toks::new();
    let mut i = 0;
    while i < line.len() {
        let c = line[i];
        match c {
            b' ' | b'\t' | b'\r' | b'\n' => {
                t.flush_word(tb);
                i += 1;
            }
            b'\'' => {
                i += 1;
                while i < line.len() && line[i] != b'\'' {
                    if !t.add_byte(tb, line[i]) {
                        return t;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'"' => {
                i += 1;
                while i < line.len() && line[i] != b'"' {
                    if line[i] == b'\\' && i + 1 < line.len() {
                        let n = line[i + 1];
                        if n == b'"' || n == b'\\' || n == b'$' {
                            i += 1;
                        }
                    }
                    if !t.add_byte(tb, line[i]) {
                        return t;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'\\' => {
                if i + 1 < line.len() {
                    if !t.add_byte(tb, line[i + 1]) {
                        return t;
                    }
                    i += 2;
                } else {
                    i += 1;
                }
            }
            b'|' => {
                if i + 1 < line.len() && line[i + 1] == b'|' {
                    t.push_op(K::OrOr, tb);
                    i += 2;
                } else {
                    t.push_op(K::Pipe, tb);
                    i += 1;
                }
            }
            b'<' => {
                if i + 1 < line.len() && line[i + 1] == b'<' {
                    t.push_op(K::Hd, tb);
                    i += 2;
                } else {
                    t.push_op(K::Lt, tb);
                    i += 1;
                }
            }
            b';' => {
                t.push_op(K::Semi, tb);
                i += 1;
            }
            b'&' => {
                if i + 1 < line.len() && line[i + 1] == b'&' {
                    t.push_op(K::AndAnd, tb);
                    i += 2;
                } else {
                    t.push_op(K::Amp, tb);
                    i += 1;
                }
            }
            b'>' => {
                if i + 1 < line.len() && line[i + 1] == b'>' {
                    t.push_op(K::GtGt, tb);
                    i += 2;
                } else {
                    t.push_op(K::Gt, tb);
                    i += 1;
                }
            }
            b'$' => {
                if i + 1 < line.len() && line[i + 1] == b'?' {
                    let st = LAST_STATUS.load(Ordering::Relaxed);
                    if !t.add_status(tb, st) {
                        return t;
                    }
                    i += 2;
                } else {
                    let mut j = i + 1;
                    while j < line.len()
                        && (line[j].is_ascii_alphanumeric() || line[j] == b'_')
                    {
                        j += 1;
                    }
                    if j > i + 1 {
                        let name = &line[i + 1..j];
                        if let Some(v) = env.getenv(name) {
                            for &vc in v {
                                if !t.add_byte(tb, vc) {
                                    return t;
                                }
                            }
                        }
                        i = j;
                    } else {
                        if !t.add_byte(tb, c) {
                            return t;
                        }
                        i += 1;
                    }
                }
            }
            b'#' => {
                if t.cur.is_none() {
                    while i < line.len() && line[i] != b'\n' {
                        i += 1;
                    }
                } else {
                    if !t.add_byte(tb, c) {
                        return t;
                    }
                    i += 1;
                }
            }
            _ => {
                if !t.add_byte(tb, c) {
                    return t;
                }
                i += 1;
            }
        }
    }
    t.flush_word(tb);
    t
}

#[derive(Clone, Copy)]
struct Stage {
    first: usize,
    words: usize,
    rin: i16,
    rout: i16,
    rerr: i16,
    append: bool,
    hd: i16,
}

impl Stage {
    fn new() -> Stage {
        Stage {
            first: 0,
            words: 0,
            rin: -1,
            rout: -1,
            rerr: -1,
            append: false,
            hd: -1,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Seq,
    And,
    Or,
}

struct Cmd {
    st: [Stage; STAGE_MAX],
    n: usize,
    bg: bool,
    op: Op,
}

impl Cmd {
    fn new() -> Cmd {
        Cmd {
            st: [Stage::new(); STAGE_MAX],
            n: 0,
            bg: false,
            op: Op::Seq,
        }
    }
}

fn parse_command(t: &Toks, pos: &mut usize) -> Result<Option<Cmd>, ()> {
    let mut cmd = Cmd::new();
    let mut cur = Stage::new();
    while *pos < t.n {
        let i = *pos;
        let k = t.k[i];
        match k {
            K::Word => {
                if cur.words == 0 {
                    cur.first = i;
                }
                cur.words += 1;
                if cur.words > WORDS_MAX {
                    return Err(());
                }
                cmd.st[cmd.n] = cur;
                *pos += 1;
            }
            K::Pipe => {
                if cur.words == 0 {
                    return Err(());
                }
                if cmd.n + 1 >= STAGE_MAX {
                    return Err(());
                }
                cmd.n += 1;
                cur = Stage::new();
                cmd.st[cmd.n] = cur;
                *pos += 1;
            }
            K::Lt | K::Gt | K::GtGt => {
                if *pos + 1 >= t.n || t.k[*pos + 1] != K::Word {
                    return Err(());
                }
                let tgt = (*pos + 1) as i16;
                match k {
                    K::Lt => cur.rin = tgt,
                    K::Gt => {
                        cur.rout = tgt;
                        cur.append = false;
                    }
                    _ => {
                        cur.rout = tgt;
                        cur.append = true;
                    }
                }
                cmd.st[cmd.n] = cur;
                *pos += 2;
            }
            K::Semi => {
                *pos += 1;
                break;
            }
            K::AndAnd => {
                cmd.op = Op::And;
                *pos += 1;
                break;
            }
            K::OrOr => {
                cmd.op = Op::Or;
                *pos += 1;
                break;
            }
            K::Hd => {
                if *pos + 1 >= t.n || t.k[*pos + 1] != K::Word {
                    return Err(());
                }
                cur.hd = (*pos + 1) as i16;
                cmd.st[cmd.n] = cur;
                *pos += 2;
            }
            K::Amp => {
                cmd.bg = true;
                *pos += 1;
                break;
            }
        }
    }
    if cur.words > 0 || cur.rin >= 0 || cur.rout >= 0 || cur.rerr >= 0 || cur.hd >= 0 {
        cmd.n += 1;
    }
    if cmd.n == 0 {
        return Ok(None);
    }
    Ok(Some(cmd))
}

struct Env {
    ent: [([u8; ENT_MAX], usize); ENV_MAX],
    n: usize,
}

impl Env {
    fn new(args: &Args) -> Env {
        let mut e = Env {
            ent: [([0; ENT_MAX], 0); ENV_MAX],
            n: 0,
        };
        let mut i = 0;
        loop {
            match unsafe { args.env(i) } {
                None => break,
                Some(v) => {
                    e.put(v);
                    i += 1;
                }
            }
        }
        e
    }

    fn put(&mut self, v: &[u8]) {
        if self.n >= ENV_MAX {
            return;
        }
        let l = v.len().min(ENT_MAX - 1);
        self.ent[self.n].0[..l].copy_from_slice(&v[..l]);
        self.ent[self.n].0[l] = 0;
        self.ent[self.n].1 = l;
        self.n += 1;
    }

    fn getenv(&self, name: &[u8]) -> Option<&[u8]> {
        let mut i = 0;
        while i < self.n {
            let (b, l) = &self.ent[i];
            let e = &b[..*l];
            if e.len() > name.len() && e.starts_with(name) && e[name.len()] == b'=' {
                return Some(&e[name.len() + 1..]);
            }
            i += 1;
        }
        None
    }

    fn set(&mut self, entry: &[u8]) {
        let mut eq = None;
        let mut i = 0;
        while i < entry.len() {
            if entry[i] == b'=' {
                eq = Some(i);
                break;
            }
            i += 1;
        }
        let Some(eq) = eq else { return };
        let name = &entry[..eq];
        let mut i = 0;
        while i < self.n {
            let (b, l) = &self.ent[i];
            let e = &b[..*l];
            if e.len() > name.len() && e.starts_with(name) && e[name.len()] == b'=' {
                let l = entry.len().min(ENT_MAX - 1);
                self.ent[i].0[..l].copy_from_slice(&entry[..l]);
                self.ent[i].0[l] = 0;
                self.ent[i].1 = l;
                return;
            }
            i += 1;
        }
        self.put(entry);
    }

    fn print(&self) {
        let mut i = 0;
        while i < self.n {
            let (b, l) = &self.ent[i];
            out(&b[..*l]);
            out(b"\n");
            i += 1;
        }
    }
}

fn eq(a: &[u8], b: &[u8]) -> bool {
    a == b
}

fn is_builtin(name: &[u8]) -> bool {
    eq(name, b"cd")
        || eq(name, b"pwd")
        || eq(name, b"echo")
        || eq(name, b"exit")
        || eq(name, b"env")
        || eq(name, b"export")
        || eq(name, b"version")
        || eq(name, b"test")
        || eq(name, b"[")
        || eq(name, b"jobs")
        || eq(name, b"fg")
        || eq(name, b"bg")
        || eq(name, b"wait")
}

fn num_parse(b: &[u8]) -> Option<i32> {
    if b.is_empty() {
        return None;
    }
    let mut v: i64 = 0;
    let mut neg = false;
    let mut i = 0;
    if b[0] == b'-' {
        neg = true;
        i = 1;
    }
    while i < b.len() {
        if !(b'0'..=b'9').contains(&b[i]) {
            return None;
        }
        v = v * 10 + (b[i] - b'0') as i64;
        if v > 1_000_000 {
            v = 1_000_000;
        }
        i += 1;
    }
    Some(if neg { (-v) as i32 } else { v as i32 })
}

fn builtin_run(name: &[u8], words: &[&[u8]], env: &mut Env) -> i32 {
    if eq(name, b"cd") {
        let tgt: &[u8] = if words.len() > 1 {
            words[1]
        } else {
            match env.getenv(b"HOME") {
                Some(h) => h,
                None => b"/",
            }
        };
        match fs::chdir(tgt) {
            Ok(()) => 0,
            Err(e) => {
                out(b"dashell: cd: ");
                out(tgt);
                out(b": ");
                out(e.name().as_bytes());
                out(b"\n");
                1
            }
        }
    } else if eq(name, b"pwd") {
        let mut buf = [0u8; PATH_MAX];
        match fs::getcwd(&mut buf) {
            Ok(n) => {
                out(&buf[..n]);
                out(b"\n");
                0
            }
            Err(e) => {
                out(b"dashell: pwd: ");
                out(e.name().as_bytes());
                out(b"\n");
                1
            }
        }
    } else if eq(name, b"echo") {
        let mut i = 1;
        let mut nl = true;
        if words.len() > 1 && eq(words[1], b"-n") {
            nl = false;
            i = 2;
        }
        let mut first = true;
        while i < words.len() {
            if !first {
                out(b" ");
            }
            first = false;
            out(words[i]);
            i += 1;
        }
        if nl {
            out(b"\n");
        }
        0
    } else if eq(name, b"env") {
        env.print();
        0
    } else if eq(name, b"export") {
        let mut i = 1;
        while i < words.len() {
            env.set(words[i]);
            i += 1;
        }
        0
    } else if eq(name, b"version") {
        out(b"dashell ");
        out(VERSION.as_bytes());
        out(b"\n");
        0
    } else if eq(name, b"exit") {
        let code = if words.len() > 1 {
            num_parse(words[1]).unwrap_or(0)
        } else {
            LAST_STATUS.load(Ordering::Relaxed)
        };
        shell_exit(code & 0xff)
    } else if eq(name, b"test") || eq(name, b"[") {
        test_run(name, words)
    } else if eq(name, b"jobs") {
        jobs_poll();
        jobs_list();
        0
    } else if eq(name, b"fg") {
        job_fg(words)
    } else if eq(name, b"bg") {
        job_bg(words)
    } else if eq(name, b"wait") {
        builtin_wait(words)
    } else {
        0
    }
}

fn file_probe(v: &[u8], op: &[u8]) -> Result<bool, ()> {
    if v.is_empty() || v.len() >= PATH_MAX {
        return Ok(false);
    }
    let mut buf = [0u8; PATH_MAX];
    buf[..v.len()].copy_from_slice(v);
    let path = &buf[..v.len() + 1];
    if eq(op, b"-L") || eq(op, b"-h") {
        return Ok(stat::lstat(path).map(|s| s.is_lnk()).unwrap_or(false));
    }
    let st = match stat::stat(path) {
        Ok(s) => s,
        Err(_) => return Ok(false),
    };
    if eq(op, b"-e") {
        return Ok(true);
    }
    if eq(op, b"-d") {
        return Ok(st.is_dir());
    }
    if eq(op, b"-f") {
        return Ok(st.is_reg());
    }
    if eq(op, b"-s") {
        return Ok(st.size > 0);
    }
    if eq(op, b"-r") {
        return Ok(st.mode_bits() & 0o444 != 0);
    }
    if eq(op, b"-w") {
        return Ok(st.mode_bits() & 0o222 != 0);
    }
    if eq(op, b"-x") {
        return Ok(st.mode_bits() & 0o111 != 0);
    }
    Err(())
}

fn t_unary(op: &[u8], v: &[u8]) -> Result<bool, ()> {
    if eq(op, b"-z") {
        return Ok(v.is_empty());
    }
    if eq(op, b"-n") {
        return Ok(!v.is_empty());
    }
    file_probe(v, op)
}

fn t_binary(x: &[u8], op: &[u8], y: &[u8]) -> Result<bool, ()> {
    if eq(op, b"=") || eq(op, b"==") {
        return Ok(x == y);
    }
    if eq(op, b"!=") {
        return Ok(x != y);
    }
    let a = num_parse(x).ok_or(())?;
    let b = num_parse(y).ok_or(())?;
    if eq(op, b"-eq") {
        return Ok(a == b);
    }
    if eq(op, b"-ne") {
        return Ok(a != b);
    }
    if eq(op, b"-lt") {
        return Ok(a < b);
    }
    if eq(op, b"-le") {
        return Ok(a <= b);
    }
    if eq(op, b"-gt") {
        return Ok(a > b);
    }
    if eq(op, b"-ge") {
        return Ok(a >= b);
    }
    Err(())
}

fn t_primary(a: &[&[u8]]) -> Result<bool, ()> {
    match a.len() {
        1 => Ok(!a[0].is_empty()),
        2 => t_unary(a[0], a[1]),
        3 => t_binary(a[0], a[1], a[2]),
        _ => Err(()),
    }
}

fn t_not(a: &[&[u8]]) -> Result<bool, ()> {
    if a.len() > 1 && eq(a[0], b"!") {
        return Ok(!t_not(&a[1..])?);
    }
    t_primary(a)
}

fn t_and(a: &[&[u8]]) -> Result<bool, ()> {
    let mut i = 1;
    while i + 1 < a.len() {
        if eq(a[i], b"-a") {
            return Ok(t_and(&a[..i])? && t_and(&a[i + 1..])?);
        }
        i += 1;
    }
    t_not(a)
}

fn t_or(a: &[&[u8]]) -> Result<bool, ()> {
    let mut i = 1;
    while i + 1 < a.len() {
        if eq(a[i], b"-o") {
            return Ok(t_or(&a[..i])? || t_or(&a[i + 1..])?);
        }
        i += 1;
    }
    t_and(a)
}

fn test_run(name: &[u8], words: &[&[u8]]) -> i32 {
    let mut a: [&[u8]; WORDS_MAX] = [b""; WORDS_MAX];
    let mut n = 0usize;
    if eq(name, b"[") {
        if words.len() < 2 || words[words.len() - 1] != b"]" {
            out(b"dashell: [: missing ]\n");
            return 2;
        }
        for w in &words[1..words.len() - 1] {
            a[n] = w;
            n += 1;
        }
    } else {
        for w in &words[1..] {
            a[n] = w;
            n += 1;
        }
    }
    if n == 0 {
        return 1;
    }
    match t_or(&a[..n]) {
        Ok(v) => {
            if v {
                0
            } else {
                1
            }
        }
        Err(()) => {
            out(b"dashell: ");
            out(name);
            out(b": unexpected argument\n");
            2
        }
    }
}

fn jobs_ptr() -> *mut Job {
    addr_of!(JOBS) as *mut Job
}

fn job_read(i: usize) -> Job {
    unsafe { jobs_ptr().add(i).read() }
}

fn job_cmd_slice(i: usize) -> &'static [u8] {
    unsafe {
        let j = jobs_ptr().add(i);
        core::slice::from_raw_parts((*j).cmd.as_ptr(), (*j).clen)
    }
}

fn job_free(i: usize) {
    unsafe { jobs_ptr().add(i).write(Job::new()) }
}

fn job_set_state(i: usize, st: u8) {
    unsafe { (*jobs_ptr().add(i)).state = st }
}

fn job_by_jid(jid: i32) -> Option<usize> {
    for i in 0..JOB_MAX {
        let j = job_read(i);
        if j.state != 0 && j.jid == jid {
            return Some(i);
        }
    }
    None
}

fn job_last() -> Option<usize> {
    let mut best: Option<(usize, i32)> = None;
    for i in 0..JOB_MAX {
        let j = job_read(i);
        if j.state != 0 && best.map(|(_, b)| j.jid > b).unwrap_or(true) {
            best = Some((i, j.jid));
        }
    }
    best.map(|(i, _)| i)
}

fn job_add(pid: i32, seg: &[u8]) -> i32 {
    let mut jid = 1;
    for i in 0..JOB_MAX {
        let j = job_read(i);
        if j.state != 0 && j.jid >= jid {
            jid = j.jid + 1;
        }
    }
    let mut slot = None;
    for i in 0..JOB_MAX {
        if job_read(i).state == 0 {
            slot = Some(i);
            break;
        }
    }
    let Some(i) = slot else { return 0 };
    let l = seg.len().min(JOB_CMD_MAX);
    let mut cmd = [0u8; JOB_CMD_MAX];
    cmd[..l].copy_from_slice(&seg[..l]);
    unsafe {
        let j = jobs_ptr().add(i);
        (*j).jid = jid;
        (*j).pid = pid;
        (*j).state = JS_RUN;
        (*j).cmd = cmd;
        (*j).clen = l;
    }
    jid
}

fn job_pick(words: &[&[u8]]) -> Option<usize> {
    if words.len() < 2 {
        return job_last();
    }
    let mut spec = words[1];
    if spec.first() == Some(&b'%') {
        spec = &spec[1..];
    }
    let n = num_parse(spec)?;
    job_by_jid(n)
}

fn jobs_poll() {
    let interactive = INTERACTIVE.load(Ordering::Relaxed);
    for i in 0..JOB_MAX {
        let j = job_read(i);
        if j.state == 0 || j.state == JS_DONE {
            continue;
        }
        match process::wait4(j.pid, WNOHANG | WUNTRACED | WCONTINUED) {
            Ok((0, _)) => {}
            Ok((_, st)) => {
                if st == 0xffff {
                    job_set_state(i, JS_RUN);
                } else if st & 0xff == 0x7f {
                    job_set_state(i, JS_STOP);
                } else {
                    job_set_state(i, JS_DONE);
                    if interactive {
                        out(b"[");
                        write_num(j.jid as u64);
                        out(b"]  Done  ");
                        out(job_cmd_slice(i));
                        out(b"\n");
                        job_free(i);
                    }
                }
            }
            Err(_) => job_set_state(i, JS_DONE),
        }
    }
}

fn jobs_list() {
    for i in 0..JOB_MAX {
        let j = job_read(i);
        if j.state == 0 {
            continue;
        }
        out(b"[");
        write_num(j.jid as u64);
        out(b"]  ");
        write_num(j.pid as u64);
        out(b"  ");
        let s: &[u8] = match j.state {
            JS_RUN => b"Running",
            JS_STOP => b"Stopped",
            _ => b"Done",
        };
        out(s);
        out(b"  ");
        out(job_cmd_slice(i));
        out(b"\n");
        if j.state == JS_DONE {
            job_free(i);
        }
    }
}

fn job_wait(i: usize) -> i32 {
    loop {
        let pid = job_read(i).pid;
        match process::wait4(pid, WUNTRACED | WCONTINUED) {
            Ok((_, st)) => {
                if st == 0xffff {
                    job_set_state(i, JS_RUN);
                    continue;
                }
                if st & 0xff == 0x7f {
                    job_set_state(i, JS_STOP);
                    out(b"[");
                    let j = job_read(i);
                    write_num(j.jid as u64);
                    out(b"]  Stopped  ");
                    out(job_cmd_slice(i));
                    out(b"\n");
                    return 128 + ((st >> 8) & 0x7f);
                }
                job_free(i);
                return status_code(st);
            }
            Err(e) => {
                job_free(i);
                if e.0 == 4 {
                    continue;
                }
                return 0;
            }
        }
    }
}

fn job_fg(words: &[&[u8]]) -> i32 {
    jobs_poll();
    let Some(i) = job_pick(words) else {
        out(b"dashell: fg: no such job\n");
        return 1;
    };
    let j = job_read(i);
    if j.state == JS_STOP {
        let _ = signal::kill(j.pid, signal::SIGCONT);
    }
    out(job_cmd_slice(i));
    out(b"\n");
    job_wait(i)
}

fn job_bg(words: &[&[u8]]) -> i32 {
    jobs_poll();
    let Some(i) = job_pick(words) else {
        out(b"dashell: bg: no such job\n");
        return 1;
    };
    if job_read(i).state != JS_STOP {
        return 0;
    }
    let pid = job_read(i).pid;
    let _ = signal::kill(pid, signal::SIGCONT);
    job_set_state(i, JS_RUN);
    let c = job_cmd_slice(i);
    out(c);
    if c[c.len() - 1] != b'&' {
        out(b" &");
    }
    out(b"\n");
    0
}

fn wait_all() -> i32 {
    let mut code = 0;
    let mut i = 0;
    while i < JOB_MAX {
        let j = job_read(i);
        if j.state == 0 {
            i += 1;
            continue;
        }
        loop {
            match process::wait4(j.pid, WUNTRACED | WCONTINUED) {
                Ok((_, st)) => {
                    if st == 0xffff {
                        job_set_state(i, JS_RUN);
                        continue;
                    }
                    if st & 0xff == 0x7f {
                        job_set_state(i, JS_STOP);
                        out(b"[");
                        let j2 = job_read(i);
                        write_num(j2.jid as u64);
                        out(b"]  Stopped  ");
                        out(job_cmd_slice(i));
                        out(b"\n");
                        break;
                    }
                    code = status_code(st);
                    job_free(i);
                    break;
                }
                Err(e) => {
                    if e.0 == 4 {
                        continue;
                    }
                    job_free(i);
                    break;
                }
            }
        }
        i += 1;
    }
    code
}

fn builtin_wait(words: &[&[u8]]) -> i32 {
    jobs_poll();
    if words.len() < 2 {
        return wait_all();
    }
    let w = words[1];
    let idx = if w.first() == Some(&b'%') {
        num_parse(&w[1..]).and_then(job_by_jid)
    } else if let Some(n) = num_parse(w) {
        (0..JOB_MAX)
            .find(|&i| {
                let j = job_read(i);
                j.state != 0 && j.pid == n as i32
            })
            .or_else(|| job_by_jid(n))
    } else {
        None
    };
    let Some(i) = idx else {
        out(b"dashell: wait: no such job\n");
        return 127;
    };
    job_wait(i)
}

fn words_of<'a>(t: &'a Toks, st: &Stage, tb: &'a [u8]) -> [&'a [u8]; WORDS_MAX] {
    let mut arr: [&[u8]; WORDS_MAX] = [b""; WORDS_MAX];
    let mut i = 0;
    let mut wi = st.first;
    while i < st.words {
        arr[i] = t.word(wi, tb);
        wi += 1;
        i += 1;
    }
    arr
}

fn exec_external(
    t: &Toks,
    st: &Stage,
    env: &Env,
    tb: &[u8],
    argbuf: &mut [u8],
    pathbuf: &mut [u8],
) -> i32 {
    let mut argv: [*const u8; WORDS_MAX + 1] = [core::ptr::null(); WORDS_MAX + 1];
    let mut used = 0usize;
    let mut wi = st.first;
    let mut count = 0usize;
    while count < st.words {
        let w = t.word(wi, tb);
        let wl = w.len();
        if used + wl + 1 > argbuf.len() {
            out(b"dashell: argument too long\n");
            return 1;
        }
        argbuf[used..used + wl].copy_from_slice(w);
        argbuf[used + wl] = 0;
        argv[count] = unsafe { argbuf.as_ptr().add(used) };
        used += wl + 1;
        wi += 1;
        count += 1;
    }
    let name = t.word(st.first, tb);
    let mut envp: [*const u8; ENV_MAX + 1] = [core::ptr::null(); ENV_MAX + 1];
    let mut en = 0;
    while en < env.n {
        envp[en] = env.ent[en].0.as_ptr();
        en += 1;
    }
    if name.contains(&b'/') {
        if name.len() >= pathbuf.len() {
            out(b"dashell: path too long\n");
            return 1;
        }
        pathbuf[..name.len()].copy_from_slice(name);
        pathbuf[name.len()] = 0;
        match unsafe { process::execve(&pathbuf[..name.len()], &argv, &envp) } {
            Ok(()) => 0,
            Err(e) => {
                out(b"dashell: ");
                out(name);
                out(b": ");
                out(e.name().as_bytes());
                out(b"\n");
                126
            }
        }
    } else {
        let path = match env.getenv(b"PATH") {
            Some(p) if !p.is_empty() => p,
            _ => b"/bin",
        };
        let mut dl = 0usize;
        let mut i = 0usize;
        loop {
            let at_end = i == path.len();
            if at_end || path[i] == b':' {
                let dir = &path[dl..i];
                dl = i + 1;
                let total = dir.len() + 1 + name.len();
                if total < pathbuf.len() {
                    pathbuf[..dir.len()].copy_from_slice(dir);
                    pathbuf[dir.len()] = b'/';
                    pathbuf[dir.len() + 1..total].copy_from_slice(name);
                    pathbuf[total] = 0;
                    match unsafe { process::execve(&pathbuf[..total], &argv, &envp) } {
                        Ok(()) => return 0,
                        Err(e) => {
                            if e.0 != 2 {
                                out(b"dashell: ");
                                out(&pathbuf[..total]);
                                out(b": ");
                                out(e.name().as_bytes());
                                out(b"\n");
                                return 126;
                            }
                        }
                    }
                }
                if at_end {
                    break;
                }
            }
            i += 1;
        }
        out(b"dashell: ");
        out(name);
        out(b": command not found\n");
        127
    }
}

fn status_code(st: i32) -> i32 {
    if st & 0x7f != 0 {
        128 + (st & 0x7f)
    } else {
        (st >> 8) & 0xff
    }
}

fn apply_redirects(t: &Toks, st: &Stage, tb: &[u8]) -> bool {
    if st.rin >= 0 {
        let p = t.word(st.rin as usize, tb);
        match io::open(p, io::O_RDONLY, 0) {
            Ok(f) => {
                if io::dup2(f, io::Fd(0)).is_err() {
                    return false;
                }
                let _ = io::close(f);
            }
            Err(e) => {
                out(b"dashell: ");
                out(p);
                out(b": ");
                out(e.name().as_bytes());
                out(b"\n");
                return false;
            }
        }
    }
    if st.rout >= 0 {
        let p = t.word(st.rout as usize, tb);
        let flags = io::O_WRONLY
            | io::O_CREAT
            | if st.append {
                io::O_APPEND
            } else {
                io::O_TRUNC
            };
        match io::open(p, flags, 0o644) {
            Ok(f) => {
                if io::dup2(f, io::Fd(1)).is_err() {
                    return false;
                }
                let _ = io::close(f);
            }
            Err(e) => {
                out(b"dashell: ");
                out(p);
                out(b": ");
                out(e.name().as_bytes());
                out(b"\n");
                return false;
            }
        }
    }
    true
}

fn child_reset_signals() {
    let dfl = SigAction::dfl();
    unsafe { signal::sigaction(signal::SIGINT, &dfl, None) }.ok();
    unsafe { signal::sigaction(signal::SIGQUIT, &dfl, None) }.ok();
    unsafe { signal::sigaction(signal::SIGTSTP, &dfl, None) }.ok();
}

fn run_stage(t: &Toks, st: &Stage, env: &mut Env, tb: &[u8]) -> i32 {
    if st.words == 0 {
        return 0;
    }
    let name = t.word(st.first, tb);
    if is_builtin(name) {
        let words = words_of(t, st, tb);
        return builtin_run(name, &words[..st.words], env);
    }
    let mut argbuf = [0u8; ARG_MAX];
    let mut pathbuf = [0u8; PATH_MAX];
    exec_external(t, st, env, tb, &mut argbuf, &mut pathbuf)
}

fn run_command(t: &Toks, cmd: &Cmd, env: &mut Env, tb: &[u8], seg: &[u8]) -> i32 {
    let was_raw = RAW_ON.swap(false, Ordering::Relaxed);
    if was_raw {
        tty_apply_saved();
    }
    let code = run_command_inner(t, cmd, env, tb, seg);
    if was_raw {
        tty_apply_raw();
    }
    code
}

fn run_command_inner(t: &Toks, cmd: &Cmd, env: &mut Env, tb: &[u8], seg: &[u8]) -> i32 {
    if cmd.n == 0 {
        return 0;
    }
    let first_name = t.word(cmd.st[0].first, tb);
    if !cmd.bg
        && cmd.n == 1
        && cmd.st[0].rin < 0
        && cmd.st[0].rout < 0
        && cmd.st[0].rerr < 0
        && cmd.st[0].hd < 0
        && is_builtin(first_name)
    {
        let words = words_of(t, &cmd.st[0], tb);
        return builtin_run(first_name, &words[..cmd.st[0].words], env);
    }
    let mut pids: [i32; STAGE_MAX] = [0; STAGE_MAX];
    let mut npids = 0usize;
    let mut prev_r: Option<Fd> = None;
    let mut fork_err = false;
    let mut i = 0;
    while i < cmd.n {
        let next = if i + 1 < cmd.n { io::pipe().ok() } else { None };
        match unsafe { process::fork() } {
            Ok(0) => {
                if let Some((r, _)) = next {
                    let _ = io::close(r);
                }
                if let Some(r) = prev_r {
                    let _ = io::dup2(r, io::Fd(0));
                    let _ = io::close(r);
                }
                if let Some((_, w)) = next {
                    let _ = io::dup2(w, io::Fd(1));
                    let _ = io::close(w);
                }
                if cmd.st[i].hd >= 0 {
                    if let Ok((r, w)) = io::pipe() {
                        let bl = unsafe { addr_of!(HD_BLEN).read() };
                        let body =
                            unsafe { core::slice::from_raw_parts(addr_of!(HD_BODY) as *const u8, bl) };
                        let _ = io::write(w, body);
                        let _ = io::close(w);
                        let _ = io::dup2(r, io::Fd(0));
                        let _ = io::close(r);
                    }
                }
                if !apply_redirects(t, &cmd.st[i], tb) {
                    process::exit(1)
                }
                child_reset_signals();
                let code = run_stage(t, &cmd.st[i], env, tb);
                process::exit(code & 0xff)
            }
            Ok(p) => {
                pids[npids] = p as i32;
                npids += 1;
                if let Some(r) = prev_r {
                    let _ = io::close(r);
                }
                prev_r = match next {
                    Some((r, w)) => {
                        let _ = io::close(w);
                        Some(r)
                    }
                    None => None,
                };
                i += 1;
            }
            Err(_) => {
                if let Some((r, w)) = next {
                    let _ = io::close(r);
                    let _ = io::close(w);
                }
                if let Some(r) = prev_r {
                    let _ = io::close(r);
                }
                fork_err = true;
                break;
            }
        }
    }
    if let Some(r) = prev_r {
        let _ = io::close(r);
    }
    if fork_err {
        out(b"dashell: fork failed\n");
        return LAST_STATUS.load(Ordering::Relaxed);
    }
    if !cmd.bg {
        let mut code = 0;
        let mut j = 0;
        while j < npids {
            loop {
                match process::wait4(pids[j], WUNTRACED | WCONTINUED) {
                    Ok((_, st)) => {
                        if st == 0xffff {
                            continue;
                        }
                        if st & 0xff == 0x7f {
                            let jid = job_add(pids[j], seg);
                            if jid > 0 {
                                let i = job_by_jid(jid).unwrap_or(0);
                                job_set_state(i, JS_STOP);
                                out(b"[");
                                write_num(jid as u64);
                                out(b"]  Stopped  ");
                                out(job_cmd_slice(i));
                                out(b"\n");
                            }
                            return 128 + ((st >> 8) & 0x7f);
                        }
                        if j + 1 == npids {
                            code = status_code(st);
                        }
                        break;
                    }
                    Err(e) if e.0 == 4 => continue,
                    Err(_) => break,
                }
            }
            j += 1;
        }
        return code;
    }
    if npids > 0 {
        let last = pids[npids - 1];
        let jid = job_add(last, seg);
        out(b"[");
        if jid > 0 {
            write_num(jid as u64);
            out(b"] ");
        }
        write_num(last as u64);
        if jid == 0 {
            out(b"]");
        }
        out(b"\n");
    }
    0
}

fn seg_end(line: &[u8], start: usize) -> usize {
    let mut i = start;
    let mut sq = false;
    let mut dq = false;
    while i < line.len() {
        let c = line[i];
        if sq {
            if c == b'\'' {
                sq = false;
            }
        } else if dq {
            if c == b'\\' {
                i += 1;
            } else if c == b'"' {
                dq = false;
            }
        } else {
            match c {
                b'\'' => sq = true,
                b'"' => dq = true,
                b';' | b'\n' => return i,
                b'&' => {
                    if i + 1 < line.len() && line[i + 1] == b'&' {
                        i += 2;
                        continue;
                    }
                    return i;
                }
                _ => {}
            }
        }
        i += 1;
    }
    line.len()
}

fn hd_state() -> u8 {
    unsafe { addr_of!(HD_STATE).read() }
}

fn hd_clear() {
    unsafe {
        addr_of_mut!(HD_STATE).write(0);
        addr_of_mut!(HD_DLEN).write(0);
        addr_of_mut!(HD_BLEN).write(0);
        addr_of_mut!(HD_SLEN).write(0);
    }
}

fn hd_begin(delim: &[u8], seg: &[u8]) {
    let dl = delim.len().min(HD_DELIM_MAX);
    let sl = seg.len().min(LINE_MAX);
    unsafe {
        core::ptr::copy_nonoverlapping(delim.as_ptr(), addr_of!(HD_DELIM) as *mut u8, dl);
        core::ptr::copy_nonoverlapping(seg.as_ptr(), addr_of!(HD_SEG) as *mut u8, sl);
        addr_of_mut!(HD_DLEN).write(dl);
        addr_of_mut!(HD_SLEN).write(sl);
        addr_of_mut!(HD_BLEN).write(0);
        addr_of_mut!(HD_STATE).write(1);
    }
}

fn hd_append(line: &[u8]) {
    unsafe {
        let bl = addr_of!(HD_BLEN).read();
        if bl + line.len() + 1 > HD_BODY_MAX {
            return;
        }
        core::ptr::copy_nonoverlapping(
            line.as_ptr(),
            (addr_of!(HD_BODY) as *mut u8).add(bl),
            line.len(),
        );
        (addr_of!(HD_BODY) as *mut u8).add(bl + line.len()).write(b'\n');
        addr_of_mut!(HD_BLEN).write(bl + line.len() + 1);
    }
}

fn hd_delim_matches(line: &[u8]) -> bool {
    let dl = unsafe { addr_of!(HD_DLEN).read() };
    if line.len() != dl {
        return false;
    }
    let delim = unsafe { core::slice::from_raw_parts(addr_of!(HD_DELIM) as *const u8, dl) };
    line == delim
}

fn cmd_hd(cmd: &Cmd) -> i16 {
    let mut i = 0;
    while i < cmd.n {
        if cmd.st[i].hd >= 0 {
            return cmd.st[i].hd;
        }
        i += 1;
    }
    -1
}

fn run_line(line: &[u8], env: &mut Env, tb: &mut [u8]) {
    if hd_state() == 1 {
        if hd_delim_matches(line) {
            unsafe {
                addr_of_mut!(HD_STATE).write(2);
            }
            let sl = unsafe { addr_of!(HD_SLEN).read() };
            let mut seg = [0u8; LINE_MAX];
            unsafe {
                core::ptr::copy_nonoverlapping(addr_of!(HD_SEG) as *const u8, seg.as_mut_ptr(), sl);
            }
            run_line(&seg[..sl], env, tb);
            if hd_state() == 2 {
                hd_clear();
            }
        } else {
            hd_append(line);
        }
        return;
    }
    jobs_poll();
    let mut start = 0usize;
    while start < line.len() {
        let end = seg_end(line, start);
        let mut stop = end;
        if stop < line.len() && line[stop] != b'\n' {
            stop += 1;
        }
        if stop > start {
            run_segment(&line[start..stop], env, tb);
        }
        start = end + 1;
    }
}

fn run_segment(seg: &[u8], env: &mut Env, tb: &mut [u8]) {
    let t = tokenize(seg, tb, env);
    let tlen = t.tb_len;
    let mut pos = 0usize;
    let mut run = true;
    let mut last = 0i32;
    while pos < t.n {
        match parse_command(&t, &mut pos) {
            Ok(Some(cmd)) => {
                let hidx = cmd_hd(&cmd);
                if hidx >= 0 && hd_state() == 0 {
                    hd_begin(t.word(hidx as usize, &tb[..tlen]), seg);
                    return;
                }
                if run {
                    let code = run_command(&t, &cmd, env, &tb[..tlen], seg);
                    LAST_STATUS.store(code, Ordering::Relaxed);
                    last = code;
                    if hidx >= 0 && hd_state() == 2 {
                        hd_clear();
                    }
                }
                run = match cmd.op {
                    Op::Seq => true,
                    Op::And => last == 0,
                    Op::Or => last != 0,
                };
            }
            Ok(None) => {}
            Err(()) => {
                out(b"dashell: syntax error\n");
                LAST_STATUS.store(2, Ordering::Relaxed);
                break;
            }
        }
    }
}

fn read_line(buf: &mut [u8]) -> Option<usize> {
    let mut n = 0usize;
    loop {
        if n >= buf.len() {
            return Some(n);
        }
        let mut one = [0u8; 1];
        match io::read(io::Fd(0), &mut one) {
            Ok(0) => return if n == 0 { None } else { Some(n) },
            Ok(_) => {
                if one[0] == b'\n' {
                    return Some(n);
                }
                if one[0] != b'\r' {
                    buf[n] = one[0];
                    n += 1;
                }
            }
            Err(e) => {
                if e.0 == 4 {
                    continue;
                }
                out(b"dashell: read: ");
                out(e.name().as_bytes());
                out(b"\n");
                return None;
            }
        }
    }
}

extern "C" fn on_sigint(_: i32) {
    SIGINT_FLAG.store(true, Ordering::Relaxed);
}

struct Hist {
    lines: [[u8; LINE_MAX]; HIST_MAX],
    lens: [usize; HIST_MAX],
    n: usize,
    head: usize,
}

impl Hist {
    const fn new() -> Hist {
        Hist {
            lines: [[0; LINE_MAX]; HIST_MAX],
            lens: [0; HIST_MAX],
            n: 0,
            head: 0,
        }
    }

    fn push(&mut self, line: &[u8]) {
        if line.is_empty() {
            return;
        }
        let l = line.len().min(LINE_MAX);
        self.lines[self.head][..l].copy_from_slice(&line[..l]);
        self.lens[self.head] = l;
        self.head = (self.head + 1) % HIST_MAX;
        if self.n < HIST_MAX {
            self.n += 1;
        }
    }

    fn get(&self, back: usize) -> &[u8] {
        if back >= self.n {
            return b"";
        }
        let idx = (self.head + HIST_MAX - 1 - back) % HIST_MAX;
        &self.lines[idx][..self.lens[idx]]
    }
}

enum Feed {
    Line(usize),
    Stop,
    More,
}

struct Cands {
    name: [[u8; CAND_NAME_MAX]; CAND_MAX],
    nlen: [usize; CAND_MAX],
    dir: [bool; CAND_MAX],
    n: usize,
}

impl Cands {
    const fn new() -> Cands {
        Cands {
            name: [[0; CAND_NAME_MAX]; CAND_MAX],
            nlen: [0; CAND_MAX],
            dir: [false; CAND_MAX],
            n: 0,
        }
    }

    fn push(&mut self, name: &[u8], is_dir: bool) {
        if self.n >= CAND_MAX || name.is_empty() || name.len() >= CAND_NAME_MAX {
            return;
        }
        self.name[self.n][..name.len()].copy_from_slice(name);
        self.nlen[self.n] = name.len();
        self.dir[self.n] = is_dir;
        self.n += 1;
    }

    fn lcp(&self) -> usize {
        if self.n == 0 {
            return 0;
        }
        let mut l = self.nlen[0];
        let mut i = 1;
        while i < self.n && l > 0 {
            let a = &self.name[0][..l];
            let b = &self.name[i][..self.nlen[i]];
            let mut j = 0;
            while j < a.len() && j < b.len() && a[j] == b[j] {
                j += 1;
            }
            l = j;
            i += 1;
        }
        l
    }
}

struct Editor {
    buf: [u8; LINE_MAX],
    len: usize,
    cur: usize,
    hist: Hist,
    hist_pos: usize,
    saved_line: [u8; LINE_MAX],
    saved_len: usize,
    pend: [u8; PEND_MAX],
    pend_len: usize,
}

impl Editor {
    const fn new() -> Editor {
        Editor {
            buf: [0; LINE_MAX],
            len: 0,
            cur: 0,
            hist: Hist::new(),
            hist_pos: 0,
            saved_line: [0; LINE_MAX],
            saved_len: 0,
            pend: [0; PEND_MAX],
            pend_len: 0,
        }
    }

    fn draw(&self) {
        out(b"\r");
        if hd_state() != 0 {
            out(b"> ");
        } else {
            out(b"$ ");
        }
        out(&self.buf[..self.len]);
        out(b"\x1b[K");
        let mut back = self.len - self.cur;
        while back > 0 {
            out(b"\x1b[D");
            back -= 1;
        }
    }

    fn set_line(&mut self, line: &[u8]) {
        self.len = line.len().min(LINE_MAX);
        self.buf[..self.len].copy_from_slice(&line[..self.len]);
        self.cur = self.len;
        self.draw();
    }

    fn insert(&mut self, c: u8) {
        if self.len >= LINE_MAX {
            return;
        }
        let at_end = self.cur == self.len;
        if !at_end {
            self.buf.copy_within(self.cur..self.len, self.cur + 1);
        }
        self.buf[self.cur] = c;
        self.cur += 1;
        self.len += 1;
        if at_end {
            out(&self.buf[self.len - 1..self.len]);
        } else {
            self.draw();
        }
    }

    fn backspace(&mut self) {
        if self.cur == 0 {
            return;
        }
        if self.cur == self.len {
            self.cur -= 1;
            self.len -= 1;
            out(b"\x08 \x08");
        } else {
            self.buf.copy_within(self.cur..self.len, self.cur - 1);
            self.cur -= 1;
            self.len -= 1;
            self.draw();
        }
    }

    fn del_under(&mut self) {
        if self.cur >= self.len {
            return;
        }
        self.buf.copy_within(self.cur + 1..self.len, self.cur);
        self.len -= 1;
        self.draw();
    }

    fn kill_line(&mut self) {
        self.len = 0;
        self.cur = 0;
        out(b"\r");
        if hd_state() != 0 {
            out(b"> ");
        } else {
            out(b"$ ");
        }
        out(b"\x1b[K");
    }

    fn kill_word(&mut self) {
        let mut i = self.cur;
        while i > 0 && self.buf[i - 1] == b' ' {
            i -= 1;
        }
        while i > 0 && self.buf[i - 1] != b' ' {
            i -= 1;
        }
        if i == self.cur {
            return;
        }
        self.buf.copy_within(self.cur..self.len, i);
        self.len -= self.cur - i;
        self.cur = i;
        self.draw();
    }

    fn left(&mut self) {
        if self.cur > 0 {
            self.cur -= 1;
            self.draw();
        }
    }

    fn right(&mut self) {
        if self.cur < self.len {
            self.cur += 1;
            self.draw();
        }
    }

    fn home(&mut self) {
        self.cur = 0;
        self.draw();
    }

    fn end(&mut self) {
        self.cur = self.len;
        self.draw();
    }

    fn hist_prev(&mut self) {
        if self.hist_pos >= self.hist.n {
            return;
        }
        if self.hist_pos == 0 {
            self.saved_len = self.len;
            self.saved_line[..self.len].copy_from_slice(&self.buf[..self.len]);
        }
        self.hist_pos += 1;
        let mut tmp = [0u8; LINE_MAX];
        let src = self.hist.get(self.hist_pos - 1);
        let l = src.len();
        tmp[..l].copy_from_slice(src);
        self.set_line(&tmp[..l]);
    }

    fn hist_next(&mut self) {
        if self.hist_pos == 0 {
            return;
        }
        self.hist_pos -= 1;
        let mut tmp = [0u8; LINE_MAX];
        let l = if self.hist_pos == 0 {
            let l = self.saved_len;
            tmp[..l].copy_from_slice(&self.saved_line[..l]);
            l
        } else {
            let src = self.hist.get(self.hist_pos - 1);
            let l = src.len();
            tmp[..l].copy_from_slice(src);
            l
        };
        self.set_line(&tmp[..l]);
    }

    fn commit(&mut self) -> usize {
        let l = self.len;
        if l > 0 {
            self.hist.push(&self.buf[..l]);
        }
        self.len = 0;
        self.cur = 0;
        self.hist_pos = 0;
        l
    }

    fn esc_byte(&mut self, esc: &mut [u8; 4], esc_len: &mut usize, c: u8) {
        if *esc_len >= 4 {
            *esc_len = 0;
            return;
        }
        esc[*esc_len] = c;
        *esc_len += 1;
        if *esc_len == 2 {
            if esc[1] != b'[' && esc[1] != b'O' {
                *esc_len = 0;
            }
            return;
        }
        if esc[1] == b'O' {
            match esc[2] {
                b'A' => self.hist_prev(),
                b'B' => self.hist_next(),
                b'C' => self.right(),
                b'D' => self.left(),
                b'H' => self.home(),
                b'F' => self.end(),
                _ => {}
            }
            *esc_len = 0;
            return;
        }
        if esc[2].is_ascii_digit() {
            if c == b'~' {
                match esc[2] {
                    b'1' => self.home(),
                    b'3' => self.del_under(),
                    b'4' => self.end(),
                    _ => {}
                }
                *esc_len = 0;
            } else if *esc_len >= 4 {
                *esc_len = 0;
            }
            return;
        }
        match esc[2] {
            b'A' => self.hist_prev(),
            b'B' => self.hist_next(),
            b'C' => self.right(),
            b'D' => self.left(),
            b'H' => self.home(),
            b'F' => self.end(),
            _ => {}
        }
        *esc_len = 0;
    }

    fn feed(&mut self, chunk: &[u8], esc: &mut [u8; 4], esc_len: &mut usize) -> Feed {
        for (i, &c) in chunk.iter().enumerate() {
            if *esc_len > 0 {
                self.esc_byte(esc, esc_len, c);
                continue;
            }
            match c {
                0x1b => {
                    esc[0] = 0x1b;
                    *esc_len = 1;
                }
                b'\n' | b'\r' => {
                    out(b"\n");
                    let l = self.commit();
                    let rest = chunk.len() - i - 1;
                    if rest > self.pend.len() {
                        return Feed::Line(l);
                    }
                    if rest > 0 {
                        self.pend[..rest].copy_from_slice(&chunk[i + 1..]);
                        self.pend_len = rest;
                    }
                    return Feed::Line(l);
                }
                0x04 => {
                    if self.len == 0 {
                        out(b"\n");
                        return Feed::Stop;
                    }
                    self.del_under();
                }
                0x03 => {
                    out(b"^C\n");
                    return Feed::Line(0);
                }
                0x7f | 0x08 => self.backspace(),
                0x01 => self.home(),
                0x05 => self.end(),
                0x15 => self.kill_line(),
                0x17 => self.kill_word(),
                            b'\t' => self.complete(),
                0x20..=0x7e => self.insert(c),
                _ => {}
            }
        }
        Feed::More
    }

    fn delete_range(&mut self, from: usize, to: usize) {
        self.buf.copy_within(to..self.len, from);
        self.len -= to - from;
        self.cur = from;
    }

    fn insert_bytes(&mut self, b: &[u8]) {
        for &c in b {
            self.insert(c);
        }
    }

    fn complete(&mut self) {
        if self.cur != self.len {
            return;
        }
        let mut ws = self.cur;
        while ws > 0 && self.buf[ws - 1] != b' ' {
            ws -= 1;
        }
        let mut word = [0u8; 160];
        let wl = self.cur - ws;
        if wl == 0 || wl >= word.len() {
            return;
        }
        word[..wl].copy_from_slice(&self.buf[ws..self.cur]);
        let mut cands = Cands::new();
        if ws == 0 {
            for b in BUILTINS {
                if b.starts_with(&word[..wl]) {
                    cands.push(b, false);
                }
            }
            unsafe { add_path_cands(&word[..wl], &mut cands) };
        } else {
            let slash = word[..wl].iter().rposition(|&c| c == b'/');
            match slash {
                None => unsafe { add_dir_cands(b".\0", &word[..wl], &mut cands) },
                Some(i) => {
                    if i + 2 >= word.len() {
                        return;
                    }
                    let mut dp = [0u8; 192];
                    dp[..i + 1].copy_from_slice(&word[..i + 1]);
                    dp[i + 1] = 0;
                    unsafe { add_dir_cands(&dp[..i + 2], &word[i + 1..wl], &mut cands) };
                }
            }
        }
        if cands.n == 0 {
            return;
        }
        if cands.n == 1 {
            let mut rep = [0u8; CAND_NAME_MAX + 1];
            let cl = cands.nlen[0];
            rep[..cl].copy_from_slice(&cands.name[0][..cl]);
            rep[cl] = if cands.dir[0] { b'/' } else { b' ' };
            self.delete_range(ws, self.cur);
            self.draw();
            self.insert_bytes(&rep[..cl + 1]);
            return;
        }
        let l = cands.lcp();
        if l > wl {
            let mut rep = [0u8; CAND_NAME_MAX];
            rep[..l].copy_from_slice(&cands.name[0][..l]);
            self.delete_range(ws, self.cur);
            self.draw();
            self.insert_bytes(&rep[..l]);
            return;
        }
        out(b"\r\n");
        let mut i = 0;
        while i < cands.n {
            let cl = cands.nlen[i];
            out(&cands.name[i][..cl]);
            if cands.dir[i] {
                out(b"/");
            }
            out(b"  ");
            i += 1;
        }
        out(b"\n");
        self.draw();
    }

    fn read_line_interactive(&mut self) -> Option<usize> {
        SIGINT_FLAG.store(false, Ordering::Relaxed);
        self.len = 0;
        self.cur = 0;
        self.hist_pos = 0;
        self.draw();
        let mut esc = [0u8; 4];
        let mut esc_len = 0usize;
        loop {
            if self.pend_len > 0 {
                let n = self.pend_len;
                let mut tmp = [0u8; PEND_MAX];
                tmp[..n].copy_from_slice(&self.pend[..n]);
                self.pend_len = 0;
                match self.feed(&tmp[..n], &mut esc, &mut esc_len) {
                    Feed::Line(l) => return Some(l),
                    Feed::Stop => return None,
                    Feed::More => continue,
                }
            }
            let mut chunk = [0u8; 32];
            match io::read(io::Fd(0), &mut chunk) {
                Ok(0) => {
                    out(b"\n");
                    return if self.len == 0 { None } else { Some(self.commit()) };
                }
                Err(e) => {
                    if e.0 == 4 {
                        if SIGINT_FLAG.swap(false, Ordering::Relaxed) {
                            out(b"^C\n");
                            return Some(0);
                        }
                        continue;
                    }
                    if e.0 == 5 {
                        out(b"\n");
                        return if self.len == 0 { None } else { Some(self.commit()) };
                    }
                    out(b"dashell: read: ");
                    out(e.name().as_bytes());
                    out(b"\n");
                    return None;
                }
                Ok(n) => match self.feed(&chunk[..n], &mut esc, &mut esc_len) {
                    Feed::Line(l) => return Some(l),
                    Feed::Stop => return None,
                    Feed::More => {}
                },
            }
        }
    }
}

fn tty_apply_raw() {
    let t = unsafe { addr_of!(SAVED_T).read() };
    if let Some(t) = t {
        let mut r = t;
        r.iflag &= !(termios::BRKINT
            | termios::PARMRK
            | termios::ISTRIP
            | termios::INLCR
            | termios::IGNCR
            | termios::ICRNL
            | termios::IXON);
        r.lflag &= !(termios::ECHO | termios::ECHONL | termios::ICANON | termios::IEXTEN);
        r.cc[termios::VMIN] = 1;
        r.cc[termios::VTIME] = 0;
        let _ = termios::tcsetattr(io::Fd(0), termios::TCSETSW, &r);
        RAW_ON.store(true, Ordering::Relaxed);
    }
}

fn tty_apply_saved() {
    if process::getpid() != MAIN_PID.load(Ordering::Relaxed) {
        return;
    }
    let t = unsafe { addr_of!(SAVED_T).read() };
    if let Some(t) = t {
        let _ = termios::tcsetattr(io::Fd(0), termios::TCSETSW, &t);
        RAW_ON.store(false, Ordering::Relaxed);
    }
}

fn tty_setup() {
    if !(termios::isatty(io::Fd(0)) && termios::isatty(io::Fd(1))) {
        return;
    }
    MAIN_PID.store(process::getpid(), Ordering::Relaxed);
    let _ = process::setsid();
    unsafe { termios::ioctl(io::Fd(0), termios::TIOCSCTTY, 0) }.ok();
    let _ = termios::tcsetpgrp(io::Fd(0), process::getpid() as i32);
    if let Ok(t) = termios::tcgetattr(io::Fd(0)) {
        unsafe { addr_of_mut!(SAVED_T).write(Some(t)) };
        TTY_SAVED.store(true, Ordering::Relaxed);
        tty_apply_raw();
    }
    unsafe { signal::sigaction(signal::SIGINT, &SigAction::new(on_sigint, 0), None) }.ok();
    unsafe { signal::sigaction(signal::SIGTSTP, &SigAction::ign(), None) }.ok();
}

fn tty_restore() {
    if TTY_SAVED.swap(false, Ordering::Relaxed) {
        RAW_ON.store(false, Ordering::Relaxed);
        tty_apply_saved();
    }
}

fn shell_exit(code: i32) -> ! {
    tty_restore();
    process::exit(code)
}

fn strip0(p: &[u8]) -> &[u8] {
    if p.ends_with(&[0u8]) {
        &p[..p.len() - 1]
    } else {
        p
    }
}

fn init_paths(env: &Env) {
    let p = match env.getenv(b"PATH") {
        Some(v) => v,
        None => b"/bin",
    };
    unsafe {
        let mut off = 0usize;
        let mut n = 0usize;
        let mut start = 0usize;
        let mut i = 0usize;
        while i <= p.len() {
            if i == p.len() || p[i] == b':' {
                let l = i - start;
                if i > start && l < 64 && off + l + 1 <= 512 && n < 16 {
                    core::ptr::copy_nonoverlapping(
                        p.as_ptr().add(start),
                        (addr_of!(PATHS_BUF) as *mut u8).add(off),
                        l,
                    );
                    (addr_of!(PATHS_BUF) as *mut u8).add(off + l).write(0);
                    (addr_of!(PATHS_OFF) as *mut u32).add(n).write(off as u32);
                    (addr_of!(PATHS_LEN) as *mut u16).add(n).write((l + 1) as u16);
                    off += l + 1;
                    n += 1;
                }
                start = i + 1;
            }
            i += 1;
        }
        if n == 0 {
            core::ptr::copy_nonoverlapping(b"/bin\0".as_ptr(), addr_of!(PATHS_BUF) as *mut u8, 5);
            (addr_of!(PATHS_OFF) as *mut u32).write(0);
            (addr_of!(PATHS_LEN) as *mut u16).write(5);
            n = 1;
        }
        addr_of_mut!(PATHS_N).write(n);
    }
}

unsafe fn add_dir_cands(dir: &[u8], prefix: &[u8], cands: &mut Cands) {
    let mut dbuf = [0u8; 4096];
    let fd = match io::open(dir, io::O_RDONLY, 0) {
        Ok(f) => f,
        Err(_) => return,
    };
    let base = strip0(dir);
    loop {
        match io::getdents64(fd, &mut dbuf) {
            Ok(0) => break,
            Ok(n) => {
                for d in io::Dirents::new(&dbuf[..n]) {
                    let nm = d.name;
                    if nm.is_empty() || !nm.starts_with(prefix) {
                        continue;
                    }
                    let mut full = [0u8; 192];
                    let mut fl = 0;
                    if fl + base.len() < full.len() {
                        full[fl..fl + base.len()].copy_from_slice(base);
                        fl += base.len();
                    }
                    if fl < full.len() && !base.ends_with(b"/") {
                        full[fl] = b'/';
                        fl += 1;
                    }
                    if fl + nm.len() + 1 < full.len() {
                        full[fl..fl + nm.len()].copy_from_slice(nm);
                        fl += nm.len();
                        full[fl] = 0;
                        fl += 1;
                    } else {
                        continue;
                    }
                    let is_dir = stat::stat(&full[..fl]).map(|s| s.is_dir()).unwrap_or(false);
                    cands.push(nm, is_dir);
                }
            }
            Err(_) => break,
        }
    }
    let _ = io::close(fd);
}

unsafe fn add_path_cands(prefix: &[u8], cands: &mut Cands) {
    let n = unsafe { addr_of!(PATHS_N).read() };
    let mut i = 0;
    while i < n {
        let off = unsafe { (addr_of!(PATHS_OFF) as *const u32).add(i).read() as usize };
        let len = unsafe { (addr_of!(PATHS_LEN) as *const u16).add(i).read() as usize };
        let d = unsafe { core::slice::from_raw_parts((addr_of!(PATHS_BUF) as *const u8).add(off), len) };
        unsafe { add_dir_cands(d, prefix, cands) };
        i += 1;
    }
}

fn rust_main() -> ! {
    let args = unsafe { Args::from_sp(INIT_RSP.load(Ordering::Relaxed)) };
    let mut env = Env::new(&args);
    init_paths(&env);
    let ign = SigAction::ign();
    unsafe { signal::sigaction(signal::SIGINT, &ign, None) }.ok();
    unsafe { signal::sigaction(signal::SIGQUIT, &ign, None) }.ok();
    let mut line = [0u8; LINE_MAX];
    let mut tb = [0u8; TOKBUF_MAX];
    let mut flag_i = false;
    let mut i = 1usize;
    while i < args.argc() {
        let a = unsafe { args.arg(i) }.unwrap_or(b"");
        if a == b"-c" {
            let cmd = unsafe { args.arg(i + 1) }.unwrap_or(b"");
            run_buf(cmd, &mut env, &mut tb);
            let code = LAST_STATUS.load(Ordering::Relaxed);
            shell_exit(code & 0xff)
        }
        if a == b"-i" {
            flag_i = true;
            i += 1;
            continue;
        }
        if a.first() == Some(&b'-') {
            out(b"dashell: illegal option: ");
            out(a);
            out(b"\n");
            shell_exit(2)
        }
        run_script(a, &mut env, &mut tb);
        let code = LAST_STATUS.load(Ordering::Relaxed);
        shell_exit(code & 0xff)
    }
    let interactive = flag_i || (termios::isatty(io::Fd(0)) && termios::isatty(io::Fd(1)));
    INTERACTIVE.store(interactive, Ordering::Relaxed);
    if interactive {
        tty_setup();
    }
    loop {
        jobs_poll();
        if interactive {
            let ed = unsafe { &mut *addr_of_mut!(ED) };
            let n = match ed.read_line_interactive() {
                None => shell_exit(LAST_STATUS.load(Ordering::Relaxed) & 0xff),
                Some(n) => n,
            };
            run_line(&ed.buf[..n], &mut env, &mut tb);
        } else {
            match read_line(&mut line) {
                None => shell_exit(LAST_STATUS.load(Ordering::Relaxed) & 0xff),
                Some(n) => {
                    run_line(&line[..n], &mut env, &mut tb);
                }
            }
        }
    }
}

fn run_buf(data: &[u8], env: &mut Env, tb: &mut [u8]) {
    let mut pending = [0u8; LINE_MAX];
    let mut plen = 0usize;
    let mut i = 0usize;
    while i < data.len() {
        let b = data[i];
        i += 1;
        if b == b'\n' {
            run_line(&pending[..plen], env, tb);
            plen = 0;
            continue;
        }
        if b == b'\r' {
            continue;
        }
        if plen >= pending.len() {
            run_line(&pending[..plen], env, tb);
            plen = 0;
        }
        pending[plen] = b;
        plen += 1;
    }
    if plen > 0 {
        run_line(&pending[..plen], env, tb);
    }
}

fn run_script(path: &[u8], env: &mut Env, tb: &mut [u8]) {
    let mut cpath = [0u8; PATH_MAX];
    let n = path.len().min(PATH_MAX - 1);
    cpath[..n].copy_from_slice(&path[..n]);
    let fd = match io::open(&cpath[..n + 1], io::O_RDONLY, 0) {
        Ok(f) => f,
        Err(e) => {
            out(b"dashell: ");
            out(path);
            out(b": ");
            out(e.name().as_bytes());
            out(b"\n");
            LAST_STATUS.store(127, Ordering::Relaxed);
            return;
        }
    };
    let mut chunk = [0u8; 512];
    let mut pending = [0u8; LINE_MAX];
    let mut plen = 0usize;
    loop {
        let got = match io::read(fd, &mut chunk) {
            Ok(0) => break,
            Ok(g) => g,
            Err(e) => {
                if e.0 == 4 {
                    continue;
                }
                let _ = io::close(fd);
                LAST_STATUS.store(1, Ordering::Relaxed);
                return;
            }
        };
        let mut i = 0usize;
        while i < got {
            let b = chunk[i];
            i += 1;
            if b == b'\n' {
                run_line(&pending[..plen], env, tb);
                plen = 0;
                continue;
            }
            if b == b'\r' {
                continue;
            }
            if plen >= pending.len() {
                run_line(&pending[..plen], env, tb);
                plen = 0;
            }
            pending[plen] = b;
            plen += 1;
        }
    }
    let _ = io::close(fd);
    if plen > 0 {
        run_line(&pending[..plen], env, tb);
    }
}
