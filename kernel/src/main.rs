#![no_std]
#![no_main]
#![allow(dead_code)]
#![deny(clippy::unwrap_used, clippy::expect_used)]

extern crate alloc;

#[macro_use]
mod console;
mod arch;
mod drm;
mod drm_sync;
mod blk;
mod bootinfo;
mod errno;
mod fb;
mod fb_font;
mod fs;
mod hwmon;
mod input;
mod irq;
mod kexec;
mod klog;
mod mm;
mod net;
pub use net::{igc, inet, nic, virtio_net};
mod pci;
mod virtio;
mod nv_rs;
mod nvme;
mod ahci;
mod shizoley;
mod vtd;
mod pgo;
mod prof;
#[cfg(feature = "nvidia")]
mod nvidia;

#[cfg(feature = "nvdriver")]
extern crate nv_rs_abi;
#[cfg(feature = "nvdriver")]
extern crate nv_rs_core;
#[cfg(all(feature = "nvidia", feature = "nvdriver"))]
compile_error!("features `nvidia` (NVIDIA's RM blob) and `nvdriver` (nv-rs-core) both own /dev/nvidia*: pick one");
mod power;
mod random;
mod ns;
mod seccomp;
mod sound;
mod sync;
mod syscall;
mod sysfs;
mod task;
mod time;
mod tty;
mod uapi;
mod usb;
mod vdso;

use alloc::sync::Arc;
use arch::cpu;
use fs::Inode;

static CMDLINE: sync::Once<&'static str> = sync::Once::new();
pub fn cmdline() -> &'static str { CMDLINE.try_get().copied().unwrap_or("") }

static ROOT_MOUNTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static DEFERRED_INIT_READY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
static DEFERRED_INIT_PATH: sync::SpinLock<Option<alloc::vec::Vec<u8>>> = sync::SpinLock::new(None);
static PANIC_DEPTH: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);



pub fn persist_log(path: &[u8], extra: &str) -> bool {
    persist_log_q(path, extra, false)
}

/// Same as persist_log but reports each step - used by the panic-log-test
/// boot flag to verify the save path on a live boot.
pub fn persist_log_q(path: &[u8], extra: &str, verbose: bool) -> bool {
    if !ROOT_MOUNTED.load(core::sync::atomic::Ordering::Acquire) {
        if verbose { println!("ferrite: panic-log save: root not mounted"); }
        return false
    }
    let mut data = console::kmsg_snapshot();
    if !extra.is_empty() {
        data.extend_from_slice(extra.as_bytes());
    }
    if verbose { println!("ferrite: panic-log save: snapshot {} bytes", data.len()); }
    if data.is_empty() { return false }
    let root = fs::root();
    let var = match root.lookup(b"var").or_else(|_| root.create(b"var", fs::S_IFDIR | 0o755, 0)) {
        Ok(v) => v,
        Err(e) => { if verbose { println!("ferrite: panic-log save: mkdir /var failed: {:?}", e); } return false }
    };
    let log = match var.lookup(b"log").or_else(|_| var.create(b"log", fs::S_IFDIR | 0o755, 0)) {
        Ok(l) => l,
        Err(e) => { if verbose { println!("ferrite: panic-log save: mkdir /var/log failed: {:?}", e); } return false }
    };
    let name = path.rsplit(|&b| b == b'/').next().unwrap_or(b"ferrite-panic.log");
    let file = match log.lookup(name) {
        Ok(f) => { let _ = f.truncate(0); f }
        Err(_) => match log.create(name, fs::S_IFREG | 0o644, 0) {
            Ok(f) => f,
            Err(e) => { if verbose { println!("ferrite: panic-log save: create file failed: {:?}", e); } return false }
        }
    };
    let mut off = 0usize;
    while off < data.len() {
        let Ok(n) = file.write_at(off as u64, &fs::IoSrc::K(&data[off..]), None) else { break };
        if n == 0 { break }
        off += n;
    }
    if verbose { println!("ferrite: panic-log save: wrote {} bytes", off); }
    if off < data.len() { return false }
    let _ = fs::ext4::sync_all(true);
    true
}

/// A panic from a previous boot leaves /var/log/ferrite-panic.log on the real
/// root, but the console only keeps the last screenful and cannot scroll, so
/// the head of the panic (the exception line and the first backtrace frames)
/// is lost before anyone can photograph it. Before any kthread runs, print
/// the saved log paged - one page, a 5 second pause, next page - then rotate
/// it to ferrite-panic.log.1 so each panic is shown exactly once.
fn cmdline_has(flag: &str) -> bool {
    cmdline().split(' ').any(|a| a == flag)
}

/// Print `data` paged on the console: at most `max_lines` (the tail), in
/// pages of `page_lines` lines with a `pause_s` second pause between pages.
/// The console cannot scroll and a disk save is not guaranteed, so both the
/// panic handler and the next-boot replay go through this.
fn print_log_paged(data: &[u8], max_lines: usize, page_lines: usize, pause_s: u64, header: &str) {
    let mut line_starts = alloc::vec![0usize];
    for (i, &b) in data.iter().enumerate() {
        if b == b'\n' && i + 1 < data.len() { line_starts.push(i + 1); }
    }
    let last = *line_starts.last().unwrap_or(&0);
    let skip = line_starts.len().saturating_sub(max_lines);
    if skip > 0 {
        println!("ferrite: {}: {} lines total, showing the last {} (earlier lines skipped)", header, line_starts.len(), max_lines);
    }
    println!("ferrite: =========== {} ===========", header);
    let mut shown = 0usize;
    for &s in &line_starts[skip..] {
        if shown > 0 && shown % page_lines == 0 && s != last {
            println!("ferrite: --- next page in {}s ---", pause_s);
            let target = time::now() + pause_s * 1_000_000_000;
            while time::now() < target { cpu::pause(); }
        }
        let end = data[s..].iter().position(|&b| b == b'\n').map(|p| s + p).unwrap_or(data.len());
        match core::str::from_utf8(&data[s..end]) {
            Ok(line) => println!("{}", line),
            Err(_) => println!("{:x?}", &data[s..end]),
        }
        shown += 1;
    }
    println!("ferrite: ================= END OF {} =================", header);
}

fn dump_saved_panic_log() {
    let verbose = cmdline_has("panic-log-test");
    let root = fs::root();
    let Ok(var) = root.lookup(b"var") else { if verbose { println!("ferrite: panic-log replay: no /var"); } return };
    let Ok(log) = var.lookup(b"log") else { if verbose { println!("ferrite: panic-log replay: no /var/log"); } return };
    let Ok(f) = log.lookup(b"ferrite-panic.log") else { if verbose { println!("ferrite: panic-log replay: no /var/log/ferrite-panic.log"); } return };
    let size = f.stat().size.min(96 * 1024) as usize;
    if verbose { println!("ferrite: panic-log replay: file found, stat size {}", f.stat().size); }
    if size == 0 { return }
    let mut data = alloc::vec![0u8; size];
    let Ok(n) = f.read_at(0, &mut fs::IoBuf::K(&mut data), None) else { if verbose { println!("ferrite: panic-log replay: read_at failed"); } return };
    data.truncate(n);
    if verbose { println!("ferrite: panic-log replay: read {} bytes", n); }
    if data.is_empty() || data.iter().all(|&b| b == 0 || b == b'\n' || b == b' ' || b == b'\r') { return }
    // The panic sits at the end of the kernel message buffer; the banner and
    // early boot lines matter less than the exception itself, so keep the
    // tail when the log does not fit a few pages.
    print_log_paged(&data, 80, 18, 5, "PANIC LOG FROM THE PREVIOUS BOOT");
    if let Ok(old) = log.lookup(b"ferrite-panic.log.1").or_else(|_| log.create(b"ferrite-panic.log.1", fs::S_IFREG | 0o644, 0)) {
        let _ = old.truncate(0);
        let mut off = 0usize;
        while off < data.len() {
            let Ok(w) = old.write_at(off as u64, &fs::IoSrc::K(&data[off..]), None) else { break };
            if w == 0 { break }
            off += w;
        }
    }
    let _ = f.truncate(0);
    let _ = fs::ext4::sync_all(true);
    println!("ferrite: saved panic log rotated to /var/log/ferrite-panic.log.1");
}

#[cfg(feature = "nvidia")]
pub fn trigger_deferred_init() {
    DEFERRED_INIT_READY.store(true, core::sync::atomic::Ordering::Release);
    unsafe { (*arch::smp::percpu_of(0)).need_resched.store(true, core::sync::atomic::Ordering::SeqCst); }
    if arch::gdt::cpu_id() != 0 {
        irq::send_ipi(arch::smp::apic_id_of(0), irq::RESCHED_VEC);
    }
}


pub fn poll_deferred_init() {
    if !DEFERRED_INIT_READY.swap(false, core::sync::atomic::Ordering::AcqRel) { return }
    let Some(path) = DEFERRED_INIT_PATH.lock().take() else { return };
    cpu::irq_disable();
    start_init(&path);
    cpu::irq_enable();
}

/// Mount `dev` as the root filesystem and finish the rootfs boot setup.
fn mount_root_dev(
    dev: alloc::sync::Arc<dyn crate::blk::BlockDevice>,
    label: &str,
    root_fstype: &str,
    devdir: alloc::sync::Arc<dyn fs::Inode>,
) {
    let (disk_root, fstype_name) = match root_fstype {
        "ext4" => (fs::ext4::mount(dev), "ext4"),
        "vfat" | "fat32" => (fs::fat32::mount(dev), "vfat"),
        other => panic!("unsupported rootfstype={}", other),
    };
    let disk_root = disk_root
        .unwrap_or_else(|e| panic!("mount root={} ({}) failed: {:?}", label, fstype_name, e));
    let _ = fs::umount(b"/dev");
    fs::set_root(disk_root.clone());
    fs::set_root_mount_info(label.as_bytes(), fstype_name);
    if disk_root.lookup(b"dev").is_err() {
        let _ = disk_root.create(b"dev", fs::S_IFDIR | 0o755, 0);
    }
    let _ = fs::mount(b"/dev", devdir, "devtmpfs", b"devtmpfs");
    ROOT_MOUNTED.store(true, core::sync::atomic::Ordering::Release);
    println!("ferrite: mounted root {} ({})", label, fstype_name);
}

/// Hardware fallback: try every plausible root device until one mounts and
/// actually contains our userspace. Real disks are named nvme0n1/sda/...
/// depending on the controller, so a literal root=/dev/... from the image
/// cmdline cannot be trusted outside qemu.
fn mount_root_auto(root_fstype: &'static str, devdir: alloc::sync::Arc<dyn fs::Inode>) -> bool {
    for name in ["nvme0n1p2", "nvme1n1p2", "sda2", "sdb2", "sdc2", "sda1", "nvme0n1p1", "sdb1"] {
        let Ok(dev) = blk::lookup_by_path(alloc::format!("/dev/{}", name).as_bytes()) else {
            continue;
        };
        let mounted = match root_fstype {
            "ext4" => fs::ext4::mount(dev),
            "vfat" | "fat32" => fs::fat32::mount(dev),
            _ => return false,
        };
        if let Ok(r) = mounted {
            let looks_right = r.lookup(b"bin/aetheris").is_ok() || r.lookup(b"bin/init2").is_ok();
            if looks_right {
                let _ = fs::umount(b"/dev");
                fs::set_root(r.clone());
                // leak a stable 'static label: set_root_mount_info keeps the
                // reference for the lifetime of the kernel
                let label: &'static [u8] = alloc::boxed::Box::leak(alloc::format!("/dev/{}", name).into_bytes().into_boxed_slice());
                fs::set_root_mount_info(label, root_fstype);
                if r.lookup(b"dev").is_err() {
                    let _ = r.create(b"dev", fs::S_IFDIR | 0o755, 0);
                }
                let _ = fs::mount(b"/dev", devdir, "devtmpfs", b"devtmpfs");
                ROOT_MOUNTED.store(true, core::sync::atomic::Ordering::Release);
                println!("ferrite: mounted root /dev/{} ({}) [auto]", name, root_fstype);
                return true;
            }
        }
        println!("ferrite: root=auto: /dev/{} is not our rootfs, trying next", name);
    }
    false
}

#[unsafe(no_mangle)]
pub extern "C" fn kmain(start_info: u64) -> ! {
    console::init();
    console::port80(0x10);
    let bi = bootinfo::parse_pvh(start_info);
    CMDLINE.set(bi.cmdline);
    klog::init_from_cmdline(bi.cmdline);
    let ram = &bi.ram[..bi.nram];
    let acpi = &bi.acpi[..bi.nacpi];
    for r in ram { println!("ram: {:#x}-{:#x}", r.0, r.1); }
    let max_phys = ram.iter().chain(acpi.iter()).map(|r| r.1).max().unwrap_or(0)
        .max(bi.initrd.0.saturating_add(bi.initrd.1));
    mm::frame::init(ram);
    mm::paging::init(max_phys, ram, acpi, bi.initrd, bi.rsdp);
    mm::frame::init_high(ram);
    console::port80(0x20);
    arch::gdt::init_bsp();
    arch::trap::init();
    arch::smp::init_cpu_local(0);
    task::fpu_init();
    mm::uaccess::init();
    time::init();
    random::init();
    mm::vm::init();
    vdso::init();
    let (ioapic, cpus) = bootinfo::madt(bi.rsdp);
    power::init(bi.rsdp);
    bootinfo::disable_vtd_pmr(bi.rsdp);
    vtd::init(bi.rsdp, &bi.low[..bi.nlow]);
    irq::init(ioapic);
    arch::smp::init(&cpus);
    console::port80(0x30);
    pci::init(bi.rsdp, &bi.low[..bi.nlow]);
    let (np, nf) = mm::frame::stats();
    println!("ferrite v{}: {} MiB RAM ({} MiB free), TSC {} MHz, {} CPU(s)",
        env!("CARGO_PKG_VERSION"),
        np * 4 / 1024, nf * 4 / 1024, time::tsc_khz() / 1000, cpus.len().max(1));
    println!("cmdline: {}", bi.cmdline);

    
    let root = fs::tmpfs::TmpDir::new_root();
    fs::set_root(root.clone());
    let devdir = fs::tmpfs::TmpDir::new_root();
    fs::dev::init(&devdir);
    console::port80(0x40);
    fb::init(bi.cmdline);
    syscall::fs::set_devtmpfs(devdir.clone());
    sysfs::init();
    pci::sysfs(&sysfs::root());
    fb::sysfs();
    klog::stage(1, 5, "DISPLAY & HARDWARE PROBE");
    drm::init(bi.cmdline);
    console::port80(0x50);
    nv_rs::probe();
    klog::stage(2, 5, "STORAGE, USB, NETWORK & AUDIO");
    nvme::init();
    ahci::init();
    shizoley::init();
    usb::init();
    inet::init(bi.cmdline);
    sound::init();
    if bi.cmdline.split(' ').any(|a| a == "strace") { syscall::STRACE.store(true, core::sync::atomic::Ordering::Relaxed); }
    klog::stage(3, 5, "ROOT FILESYSTEM");
    let root_arg = bi.cmdline.split(' ').find_map(|a| a.strip_prefix("root="));
    let root_fstype = bi.cmdline.split(' ').find_map(|a| a.strip_prefix("rootfstype=")).unwrap_or("ext4");
    if root_arg.is_none() && bi.initrd.1 > 0 {
        let data = unsafe { core::slice::from_raw_parts(mm::p2v(bi.initrd.0) as *const u8, bi.initrd.1 as usize) };
        match fs::cpio::unpack(data) {
            Ok(n) => println!("ferrite: initramfs: {} entries", n),
            Err(e) => println!("ferrite: initramfs unpack failed: {:?}", e),
        }
    }
    for d in [&b"dev"[..], b"proc", b"sys", b"tmp", b"run"] { let _ = root.create(d, fs::S_IFDIR | 0o755, 0); }
    let _ = fs::mount(b"/dev", devdir.clone(), "devtmpfs", b"devtmpfs");
    if let Some(root_arg) = root_arg {
        // resolve the root device: PARTUUID (stable across nvme/sd naming),
        // an explicit /dev path, or an auto-scan fallback for real hardware
        // where the boot disk may be any of nvme*/sda*/usb devices.
        if let Some(uuid) = root_arg.strip_prefix("PARTUUID=") {
            match blk::lookup_by_partuuid(uuid) {
                Ok(dev) => {
                    mount_root_dev(dev, "/dev (by PARTUUID)", root_fstype, devdir.clone());
                }
                Err(e) => {
                    println!("ferrite: root PARTUUID={} not found ({:?}), falling back to auto-scan", uuid, e);
                    if !mount_root_auto(root_fstype, devdir.clone()) {
                        panic!("root=PARTUUID={} not found and no candidate device mounts as {} — blk devices: {:?}", uuid, root_fstype, blk::list_devices());
                    }
                }
            }
        } else if root_arg == "auto" {
            if !mount_root_auto(root_fstype, devdir.clone()) {
                panic!("root=auto: no candidate device mounts as {} — blk devices: {:?}", root_fstype, blk::list_devices());
            }
        } else {
            match blk::lookup_by_path(root_arg.as_bytes()) {
                Ok(dev) => mount_root_dev(dev, root_arg, root_fstype, devdir),
                Err(e) => {
                    println!("ferrite: root={} lookup failed ({:?}), falling back to auto-scan", root_arg, e);
                    if !mount_root_auto(root_fstype, devdir) {
                        panic!("root={} lookup failed and no candidate device mounts as {} — blk devices: {:?}", root_arg, root_fstype, blk::list_devices());
                    }
                }
            }
        }
    }
    tty::init();
    if let Some((rows, cols)) = fb::fbcon_winsize() {
        tty::set_console_winsize(rows, cols);
    }
    console::port80(0x60);

    
    ns::init();
    let Ok(kmm) = mm::vm::Mm::new() else { panic!("kernel mm") };
    task::process::KERNEL_MM.set(kmm.clone());
    let idle_proc = task::process::Process::new(0, alloc::sync::Weak::new(), 0, 0);
    let idle_fs = Arc::new(sync::SpinLock::new(task::FsCtx::new_root(fs::root())));
    let idle = task::Task::new(0, idle_proc.clone(), kmm.clone(), Arc::new(sync::LazyBrRwLock::new(fs::FdTable::new())), idle_fs.clone());
    idle.set_state(task::State::Running);
    task::sched::init_idle(idle);
    task::sched::start_aps(idle_proc, idle_fs, kmm);
    time::enable_watchdog();
    hwmon::init();
    // Debug aid: write a canned panic through the real persist path so a
    // boot with panic-log-test exercises the save + paged replay round trip.
    if bi.cmdline.split(' ').any(|a| a == "panic-log-test") {
        persist_log_q(
            b"/var/log/ferrite-panic.log",
            "exc: rsp=0xffff800043308ff0 rflags=0x10246 nt=0 tf=0 cr2=0xd\n\
             panicked at kernel/src/task/signal.rs:316:9:\n\
             kernel exception v14 err=0x6 rip=0xffffffff8043bc88 cs=0x10\n\
             bt #0: 0xffffffff80203e3b (core::panicking::panic_fmt+0x2b)\n\
             bt #1: 0xffffffff8030cea4 (task::signal::exception+0x204)\n\
             bt #2: 0xffffffff8045da1a (trap_handler+0x11a)\n\
             bt #3: 0xffffffff80366ea9 (shizoley::selftest+0x29)\n\
             bt #4: 0xffffffff802ca98b (task::kthread::init+0xb)\n\
             bt #5: 0xffffffff802d9593 (ap_rust_entry+0xc3)\n",
        true,
        );
    }
    // Debug aid: deliberate panic so a boot with panic-test exercises the
    // panic log save, the exact not-saved reason and the paged in-panic
    // kernel log replay, without waiting for a real fault.
    if cmdline_has("panic-test") {
        panic!("panic-test: deliberate panic to exercise the panic log and paged replay path");
    }
    // Show a panic saved by a previous boot before the kthreads that are
    // most likely to panic again (shizoley selftest, guest boot) get started.
    dump_saved_panic_log();
    task::kthread::init();
    console::start_tx_kthread();
    usb::start_async_probe();
    if bi.cmdline.split(' ').any(|a| a == "shizoley-test") {
        let done = bi.cmdline.split(' ').any(|a| a == "shizoley-poweroff");
        task::kthread::spawn("shizoley-test", move || shizoley::selftest(done));
    }
    if let Some(p) = bi.cmdline.split(' ').find_map(|a| a.strip_prefix("shizoley-guest=")) {
        let ipath = p.as_bytes().to_vec();
        let irpath = bi.cmdline.split(' ').find_map(|a| a.strip_prefix("shizoley-initrd=")).map(|s| s.as_bytes().to_vec());
        let mut gcmd = bi.cmdline.split(' ').find_map(|a| a.strip_prefix("shizoley-cmd=")).unwrap_or("console=ttyS0,115200 earlyprintk=serial,ttyS0,115200").as_bytes().to_vec();
        if gcmd.starts_with(b"\"") {
            gcmd.remove(0);
            if gcmd.ends_with(b"\"") { gcmd.pop(); }
        }
        let done = bi.cmdline.split(' ').any(|a| a == "shizoley-poweroff");
        let attach: Option<u64> = bi.cmdline.split(' ').find_map(|a| a.strip_prefix("shizoley-attach=")).map(|v| {
            if v == "auto" {
                0 // 0 means auto-detect the AMD VGA device
            } else {
                // parse BB:DD.F
                let hex = |t: &str| u64::from_str_radix(t, 16).unwrap_or(0);
                let mut it = v.split(|c| c == ':' || c == '.');
                let b = it.next().map(hex).unwrap_or(0);
                let d = it.next().map(hex).unwrap_or(0);
                let f = it.next().map(hex).unwrap_or(0);
                (b << 8) | (d << 3) | f
            }
        });
        task::kthread::spawn("shizoley-guest", move || shizoley::guest_boot_kthread(&ipath, irpath, gcmd, done, attach));
    }

    let init_path: &[u8] = if let Some(p) = bi.cmdline.split(' ').find_map(|a| a.strip_prefix("init=")) {
        p.as_bytes()
    } else if fs::resolve_inode(None, b"/init", true).is_ok() {
        b"/init"
    } else {
        b"/sbin/init"
    };
    #[cfg(feature = "nvidia")]
    let defer_nvidia = bi.cmdline.split(' ').any(|a| a == "nvidia");
    #[cfg(not(feature = "nvidia"))]
    let defer_nvidia = false;
    #[cfg(feature = "nvdriver")]
    nv_rs::init();
    if defer_nvidia {
        #[cfg(feature = "nvidia")]
        {
            
            
            
            *DEFERRED_INIT_PATH.lock() = Some(init_path.to_vec());
            task::kthread::spawn("nvidia_init", || {
                nvidia::init();
                klog::stage(5, 5, "USERSPACE");
                trigger_deferred_init();
            });
        }
    } else {
        klog::stage(5, 5, "USERSPACE");
        start_init(init_path);
    }
    task::sched::idle_loop();
}

fn start_init(path: &[u8]) {
    sync::set_early_init(true);
    let t = task::exec::spawn_init(path);
    
    let saved = arch::gdt::percpu().current;
    arch::gdt::percpu().current = Arc::as_ptr(&t) as u64;
    {
        let con_ino = fs::resolve_inode(None, b"/dev/console", true).unwrap_or_else(|_| tty::console());
        let files = t.files();
        let mut ft = files.lock();
        for _ in 0..3 {
            let con = match fs::File::new(con_ino.clone(), fs::O_RDWR, b"/dev/console".to_vec()) {
                Ok(f) => f,
                Err(e) => panic!("cannot open /dev/console for init: {:?}", e),
            };
            if let Err(e) = ft.alloc(con, false) {
                panic!("cannot allocate init stdio fd: {:?}", e);
            }
        }
    }
    let mut frame = arch::trap::TrapFrame::default();
    let argv = alloc::vec![path.to_vec()];
    let envp = alloc::vec![b"HOME=/".to_vec(), b"TERM=linux".to_vec()];
    if let Err(e) = task::exec::execve(&mut frame, path, argv, envp) {
        panic!("cannot exec init {:?}: {:?}", core::str::from_utf8(path), e);
    }
    t.prime(&frame);
    arch::gdt::percpu().current = saved;
    sync::set_early_init(false);
    task::sched::release_cpu_state(&t);
    mm::vm::switch_to_kernel_mm();
    task::sched::wake(&t);
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    cpu::irq_disable();
    let depth = PANIC_DEPTH.fetch_add(1, core::sync::atomic::Ordering::AcqRel);
    console::port80(0xEE);
    if depth == 0 {
        arch::smp::stop_other_cpus();
    }
    unsafe {
        console::force_unlock();
        fb::force_unlock_panic();
    }
    let cpu = arch::gdt::cpu_id_safe();
    println!("\n================ KERNEL PANIC (CPU {}) ================", cpu);
    println!("ferrite kernel v{}", env!("CARGO_PKG_VERSION"));
    println!("{}", info);
    
    time::print_watchdog_snapshot();
    let mut bp: u64;
    unsafe { core::arch::asm!("mov {}, rbp", out(reg) bp, options(nomem, nostack)) };
    for i in 0..16 {
        if bp < mm::PHYS_OFFSET || (bp & 7) != 0 { break }
        let ret = unsafe { *((bp + 8) as *const u64) };
        let next = unsafe { *(bp as *const u64) };
        println!("  bt #{}: {:#x}", i, ret);
        if next <= bp || next - bp > 0x10000 { break }
        bp = next;
    }
    println!("=======================================================");
    if depth == 0 { inet::panic_netconsole(); }
    
    let mut panic_log_saved = false;
    let mut not_saved_reason: &str = "";
    if depth == 0 {
        if !ROOT_MOUNTED.load(core::sync::atomic::Ordering::Acquire) {
            not_saved_reason = "root not mounted yet";
        } else if !fs::ext4::is_panic_safe() {
            not_saved_reason = "ext4 not panic-safe (read-only, or its metadata lock is held by the faulting context)";
        } else {
            let extra = alloc::format!("\n[KERNEL PANIC CPU {}] {}\n", cpu, info);
            if persist_log(b"/var/log/ferrite-panic.log", &extra) {
                panic_log_saved = true;
            } else {
                not_saved_reason = "ext4 write failed";
            }
        }
    }
    if depth == 0 {
        if panic_log_saved {
            println!("ferrite: panic log saved to /var/log/ferrite-panic.log - it will be printed paged on the next boot");
        } else {
            println!("ferrite: panic log NOT saved ({})", not_saved_reason);
        }
        // The console cannot scroll, so the only reliable record a human can
        // photograph is the screen itself: replay the kernel log tail paged,
        // one page every 5 seconds, before anything else may terminate the
        // boot (the qemu debug exit on 0xf4, the watchdog, the reboot).
        // Disable with panic.replay=0 on the cmdline.
        if !cmdline_has("panic.replay=0") {
            let snap = console::kmsg_snapshot();
            print_log_paged(&snap, 72, 18, 5, "KERNEL LOG AT PANIC");
        }
    }
    console::mark_ram_ring_panic();
    power::mark_panic();
    
    // The isa-debug-exit device terminates qemu instantly; keep it out of
    // panic-test boots so the paged replay can finish printing.
    if !cmdline_has("panic-test") {
        unsafe { cpu::outl(0xf4, 0x7f) };
    }
    nvme::shutdown(true);
    let cl = cmdline();
    if cl.split(' ').any(|a| a == "ferrite.poweroff") {
        let deadline = time::now().saturating_add(5_000_000_000);
        while time::now() < deadline { cpu::pause(); }
        power::poweroff(0x7f);
    }
    if cl.split(' ').any(|a| a == "ferrite.panic_halt") {
        println!("ferrite: HALTED after panic (ferrite.panic_halt set)");
        loop { cpu::halt() }
    }
    let lastpf = crate::mm::vm::LAST_KPF_ADDR.load(core::sync::atomic::Ordering::Relaxed);
    if lastpf >= crate::mm::PHYS_OFFSET && lastpf < crate::mm::PHYS_OFFSET + (512u64 << 30) {
        crate::mm::paging::print_physmap_debug(lastpf);
    }
    if panic_log_saved {
        println!("ferrite: rebooting in 5s after panic (log at /var/log/ferrite-panic.log, replayed on the next boot)...");
    } else if depth == 0 {
        println!("ferrite: rebooting after panic (no log on disk: {} - the kernel log tail above was printed paged)", not_saved_reason);
    } else {
        println!("ferrite: rebooting in 5s after panic (no log on disk - photograph the screen)");
    }
    let deadline = time::now().saturating_add(5_000_000_000);
    while time::now() < deadline { cpu::pause(); }
    power::reboot();
}
