# Ferrite Architecture

Ferrite is a standalone, `#![no_std]` Ring-0 x86_64 operating system kernel written in Rust (~60k lines across `kernel/`, `loader/`, and `vdso/`). It is not a syscall proxy or wrapper around Linux: firmware or QEMU boots Ferrite directly at Ring 0, where it implements the core hardware-to-userspace stack of the Linux x86_64 ABI for `x86-64-v2` hardware (Ivy Bridge / 2012+ is the minimum supported CPU class).

Because it targets unmodified Linux x86_64 binaries (`glibc` and `musl`) while dropping decades of legacy hardware and kernel-internal compatibility layers, Ferrite runs stock Arch Linux userspace (`zsh`, `curl`, `rustc`/`cargo`, `labwc`, `foot`, `fuzzel`, `thunar`, `btop`, `fastfetch`, Chromium/Helium, `aplay`/`arecord`, `lsusb`, `evtest`) alongside its companion userland ([ferrite-userland](https://github.com/lxe/ferrite-userland)) while staying lean enough to beat tuned mainline Linux on core microbenchmarks.

---

## Implemented Subsystems (Ring 0 vs. Linux)

### 1. Boot, CPU Bring-Up, and Traps (`arch/`, `loader/`, `vdso/`)
*Linux counterparts: `arch/x86/boot`, `entry_64.S`, `smpboot.c`, `arch/x86/entry/vdso`*

- **Unified PVH entry:** Under QEMU, Ferrite boots directly through Xen PVH (`-kernel`). On UEFI/OVMF, the standalone Rust bootloader ([loader/](../loader/src/main.rs), `uefi-rs` + `ruzstd`) reads the kernel ELF and optional `.zst` initramfs from `\EFI\ferrite\`, captures the UEFI memory map, ACPI RSDP, and GOP framebuffer (`efifb=...`), calls `ExitBootServices`, and enters the exact same PVH entry point via a low-memory trampoline. The kernel itself contains zero UEFI runtime code.
- **CPU & SMP:** Brings up long mode, GDT/IDT, x2APIC (with two-step xAPIC→x2APIC transition), tickless TSC-deadline timers, ACPI MADT/MCFG parsing, and secondary CPUs via INIT-SIPI-SIPI (tested to 24 CPUs), identifying hybrid P-cores vs. E-cores via `CPUID 0x1A`.
- **Entry & vDSO:** Syscalls, exceptions, and interrupts all save a unified `TrapFrame`. Fast syscalls return via `SYSRET` and check a single per-thread pending-work flags word; `execve` and signal delivery fall back to `IRET`. A real userspace vDSO ([vdso/](../vdso/vdso.rs)) backed by a shared TSC scale page serves `clock_gettime`, `gettimeofday`, `time`, `getcpu`, and `getrandom` entirely in Ring 3.
- **Hot-reload (`kexec.rs`):** In-place `kexec_file_load` + `reboot(LINUX_REBOOT_CMD_KEXEC)` reloads a newly compiled kernel ELF without passing through firmware.

### 2. Memory Management (`mm/`)
*Linux counterparts: `mm/page_alloc.c`, `mm/mmap.c`, `mm/memory.c`, `mm/vmalloc.c`*

- **Physical & kernel memory:** All RAM (tested up to 128 GiB layouts) is direct-mapped at `0xffff_8000_0000_0000` using 1 GiB/2 MiB pages (skipping `<4 GiB` MMIO holes). A buddy frame allocator (`MAX_ORDER=15`, up to 64 MiB contiguous) with per-page refcounts and a Bonwick two-sheaf per-CPU slab allocator (`mm/heap.rs`) back kernel allocations, `vmalloc`, and `ioremap` (Uncached for MMIO registers, PAT Write-Combining for linear framebuffers).
- **Virtual memory (`mm/vm/`):** Each process owns a 4-level page table (with `PCID`/`INVPCID` to retain TLB entries across context switches) and a B-tree of VMAs supporting demand paging, lock-split SMP page-fault zeroing, a shared zero page, copy-on-write `fork`, `mmap`/`munmap`/`mprotect`/`mremap`, and fault-table-protected `rep movsb` (FSRM) user copies.

### 3. Processes, Scheduling, IPC, and Typed ABI (`task/`, `syscall/`, `uapi/`)
*Linux counterparts: `kernel/sched/`, `kernel/fork.c`, `kernel/futex/`, `fs/exec.c`, `fs/eventpoll.c`, `include/uapi/linux/`*

- **SMP scheduling:** Preemptive per-CPU run queues with work stealing, tickless TSC-deadline preemption, hybrid P-core/E-core wake placement (Intel ITMT order: idle whole P-core → E-core → P-core HT sibling), `MWAIT` idle polling (`TIF_POLLING`-style) to skip wake IPIs, and lock-free remote wake queues.
- **Execution & synchronization:** `clone`/`fork`, dynamic ELF loading (`ld-linux-x86-64.so.2`, `glibc`/`musl` TLS via `FSGSBASE`), POSIX signal delivery and `sigreturn`, per-process private `futex` hash tables, callback-driven `epoll`, `eventfd`, `timerfd`, `signalfd`, `memfd`, pipes, UNIX domain sockets (with `SCM_RIGHTS` fd passing for Wayland), and 2,048 recycled UNIX98 PTYs (`/dev/ptmx`, `/dev/pts/N`).
- **Typed Linux UAPI (`uapi/`):** Strongly typed Linux x86_64 ABI structs and constants shared across syscall handlers (`syscall/`), reducing raw magic-number casting across the Ring-3 boundary.
- **FPU state:** `XSAVES`/`XRSTORS` with lazy restore on return to userspace (`TIF_NEED_FPU_LOAD`).
- **Lock-order checking (`lockdep`):** Optional runtime lock-hierarchy graph validator (`--features lockdep`) checked under SMP stress and 24-vCPU desktop soak tests.

### 4. VFS, On-Disk & Synthetic Filesystems (`fs/`, `sysfs.rs`, `hwmon.rs`)
*Linux counterparts: `fs/namei.c`, `fs/ext4/`, `fs/jbd2/`, `fs/fat/`, `mm/shmem.c`, `fs/proc/`, `fs/sysfs/`, `drivers/hwmon/`*

- **Root & on-disk filesystems:** Supports both CPIO initramfs unpacked into page-frame-backed `tmpfs` and direct persistent-disk rootfs boot (`root=/dev/nvme0n1pN`). Native extent-based `ext4` (`fs/ext4/{mod,buf,inode}.rs`, multi-depth extent trees `0..=5`) with JBD2 crash recovery (`fs/jbd2.rs`) and read-write `FAT32` (`fs/fat32.rs`) back direct `mmap`/`execve` off disk, fronted by a dentry/path-lookup cache.
- **Pseudo-filesystems & hardware telemetry:** `devtmpfs` (`/dev/*`), `procfs` (`/proc/self/*`, `/proc/stat`, `/proc/meminfo`, `/proc/asound/*`, `/proc/cpuinfo`), `sysfs` (`/sys/bus/pci/*`, `/sys/bus/usb/*`, `/sys/class/drm/*`, `/sys/class/video4linux/*`, `/sys/devices/system/cpu/cpufreq/*`), and `hwmon.rs` (`/sys/class/hwmon/*`, `/sys/class/thermal/*`, `/sys/class/powercap/intel-rapl/*` exposing Intel `coretemp`, RAPL package wattage, yielding NVMe SMART temperatures, and Nuvoton NCT6687 Super-I/O fan RPMs and voltages).

### 5. Hardware Drivers & Subsystems
*Linux counterparts: `drivers/pci/`, `drivers/gpu/drm/`, `drivers/net/`, `sound/core/`, `drivers/usb/`, `drivers/media/usb/uvc/`, `drivers/input/`*

- **PCIe & interrupts (`pci.rs`, `irq.rs`):** ECAM config space enumeration, BAR sizing, MSI (cap `0x05`) and MSI-X (cap `0x11`) routing across a 72-vector pool (`56..=127`), and a hard safety blocklist (`PCI_BLOCKLIST`) for bare-metal protection.
- **NVMe (`nvme/`):** Per-CPU submission/completion queues routed through `QueueRing::submit`, which enforces `nvme/policy.rs`: a short admin allowlist (no Format, Sanitize, firmware, or security commands), Read/Flush anywhere, and Write only inside the namespace's explicit write grant (`nvme.rw=PARTUUID=` after both GPT copies verify, or `nvme.rw=SERIAL=`). Drives without a grant stay read-only. `sync`/`fsync` flush granted drives, and poweroff/reboot/panic perform a normal NVMe shutdown.
- **Graphics, DRM/KMS & console (`fb.rs`, `drm/`, `drm_sync.rs`, `nvidia/`, `nv_rs/`, `console.rs`):**
  - Shared DRM core (`drm/mod.rs`) + `simpledrm` (`drm/simpledrm.rs`) over Bochs VBE (QEMU) and UEFI GOP (`efifb=`) with PAT Write-Combining `mmap` and binary/timeline `drm_syncobj` (`drm_sync.rs`).
  - Native NVIDIA OpenRM + NVKMS + `nvidia-drm` OS layer (`--features nvidia`, `nvidia/drm_nv/`) supporting Atomic KMS, GEM, PRIME dma-buf, EGL/GLES 3.2, Vulkan, VA-API/NVDEC, CUDA, DisplayID 2.0 ultrawide modes (`7680x2160@120Hz`), 150 ms bounded DRM fence waits, and secondary iGPU PCI `D3hot` handoff.
  - Clean-room `#![no_std]` adapter for [nvdriver](https://github.com/nvdriver/nvdriver) (`--features nvdriver`, `nv_rs/`).
  - In-kernel VT102/`TERM=linux` framebuffer console (`fbcon`), async COM1 serial TX ring, and warm-reset RAM panic log ring.
- **Networking (`net/`):** `net/virtio_net.rs` (MSI-X, zero-copy RX buffer loans) and Intel I225-V 2.5GbE (`net/igc.rs`) behind `net/nic.rs`, feeding `net/inet.rs` (a thin `smoltcp` fork for IPv4/TCP/UDP with a 64 KiB-MTU loopback fast path and DHCPv4) alongside `AF_UNIX` (`net/mod.rs`), `AF_NETLINK` `NETLINK_ROUTE` (`net/netlink.rs`), and optional UDP netconsole logging.
- **Audio (`sound/`):** Native ALSA character major 116 (`/dev/snd/controlC*`, `/dev/snd/pcmC*D*[pc]`, `/proc/asound/*`), Linux's 20-rule `hw_params` refinement engine, `MMAP_INTERLEAVED` & `RW_INTERLEAVED` rings, xrun recovery, a kernel software mixer (`FerriteMix` master volume + live stream routing), and three hardware backends behind `pcm::Backend`: `virtio-sound-pci`, native Intel HD Audio (`sound/hda.rs`), and full-duplex USB Audio Class 1.0/2.0 (`sound/usb_audio.rs`, playback + capture with `EXTENSION_UNIT` traversal and hot-unplug/replug).
- **USB, Camera, Input & Storage (`usb/`, `input.rs`, `blk.rs`):** Native xHCI 1.1 host controller (Control with EP0 stall recovery, auto-rearming Interrupt IN, 64 KiB scatter-gather chained Bulk TRBs, HS multi-packet Isochronous, USB Hub class `0x09` with nested TT routing, and hotplug via `kworker`), USB Core + `sysfs` (`lsusb`), USB Video Class 1.x webcam driver (`usb/uvc.rs`) exposing Linux V4L2 (`/dev/video0`), USB HID wired to Linux `evdev` (`/dev/input/eventN`, `evtest`) and the interactive console TTY (`Ctrl-C`/`SIGINT`), and USB Mass Storage (BOT + SCSI) exposing `/dev/sda`.

---

## Key Design Decisions & Rationale

Major subsystems go through a research pass across existing OSes and literature, a written design doc, and differential testing against mainline Linux (see [docs/research/](research/)):

| Decision | Rationale |
|---|---|
| **Linux x86_64 binary ABI (modern 64-bit only)** | Unmodified `glibc`/`musl` toolchains, Wayland compositors, audio tools, and closed libraries (`libcuda.so`) run with zero porting. Legacy surfaces (`i386`, `vm86`, `a.out`, 8259 PIC, PIT ticks) are omitted; old x86_64 wrappers (`open`, `stat`, `fork`, `poll`) are cheap aliases of modern forms. |
| **Target `x86-64-v2` with CPUID-gated extras** | x2APIC, TSC-deadline, invariant TSC, `PCID`, `FSGSBASE` and 1 GiB direct maps are required (all present on Ivy Bridge); `INVPCID`, `SMAP` (`clac`/`stac` in uaccess) and the AVX huge-page zeroing path are CPUID-gated with conservative fallbacks, so pre-Haswell CPUs take `invlpg`/flag-free/`rep stosb` paths instead of `#UD`. |
| **UEFI loader → PVH trampoline** | Chosen over `kexec` from host Linux (Blackwell GPUs fail FLR on warm handoff and lose GOP), Limine, GRUB, and EFI stub ([bare-metal-boot.md](research/bare-metal-boot.md)). Keeps QEMU and bare metal on one identical kernel entry path with zero UEFI code inside the kernel. |
| **Standalone `ferrite-userland` repo** | Keeps the kernel repository small, fast to clone, and focused on Ring-0 Rust + ABI tests (`tests/`), while desktop apps, themes, icons, and Arch `PKGBUILD`s (`ferrite-wlroots`, `ferrite-labwc`, `ferrite-settings`, `ferrite-yapyap`, `ferrite-desktop`) evolve cleanly in [ferrite-userland](https://github.com/lxe/ferrite-userland). |
| **No `io_uring` (`ENOSYS`)** | `libuv`, `tokio`, and standard Linux userspace fall back cleanly to callback-driven `epoll`, avoiding `io_uring`'s large complexity and exploit surface ([2026-12-design-research.md](research/2026-12-design-research.md)). |
| **Path-lookup dcache + callback `epoll` + per-process `futex`** | Prevents known scaling bottlenecks in clean-slate kernels (such as `open`/`stat` lookup overhead without a dcache, O(N) `epoll` rescans, and global futex lock contention). |
| **`smoltcp` + zero-copy RX loans** | Reuses a tested TCP state machine rather than re-implementing congestion control from scratch, while zero-copy RX loans ([zero-copy-rx.md](research/zero-copy-rx.md)) keep large in-order segments in NIC DMA buffers until `recv()` copies straight to userspace. |
| **ALSA major 116 as the sole audio ABI** | Modern Linux audio daemons and direct `alsa-lib` tools all talk to the kernel through `/dev/snd/*`. Implementing ALSA's exact ioctl and `hw_params` contract ([sound.md](research/sound.md)) plus in-kernel `FerriteMix` supports both desktop mixing and direct PCM tools with one ABI. |
| **Direct Rust OS layer for NVIDIA RM (`--features nvidia`)** | Links NVIDIA's OS-agnostic `nv-kernel.o` + `nv-modeset-kernel.o` cores against a small typed Rust OS layer whose struct layouts are probed from NVIDIA headers at build time ([nvidia/PLAN.md](research/nvidia/PLAN.md)). |

---

## Known Tradeoffs & Architectural Debt

See [docs/ROADMAP.md](ROADMAP.md) for the full architectural steering thesis, comparison against framekernel/verified OS designs (Asterinas/`ostd`, Verus, Kani, seL4), and the multi-milestone hardening plan.

1. **VMA & frame-allocator locking concurrency:** While the kernel has a Bonwick two-sheaf per-CPU slab allocator (`mm/heap.rs`) and lock-split SMP page-fault zeroing, the global buddy frame allocator and per-process `Mm` lock can still contend under extreme high-core-count `mmap`/fault storms compared to per-VMA locks / LLFree ([2026-12-design-research.md](research/2026-12-design-research.md)).
2. **Synchronous polling on slow control paths:** High-rate data paths (`virtio-net`, `igc`, ALSA PCM, xHCI Bulk/Interrupt/Isoch, NVMe) are interrupt-driven with waitqueues and `kworker` deferred work, while several low-frequency control/probe paths still spin-poll with bounded timeouts.
3. **Intentional absence of security isolation:** No UID/GID permission enforcement, `seccomp`, namespaces, cgroups, KASLR, KPTI, or CPU speculative-execution mitigations (`VERW` for E-core RFDS / `BHI_DIS_S`). Performance comparisons therefore always report against both stock and `mitigations=off nokaslr` tuned Linux.

---

## Validation

Kernel behavior is validated continuously through:
- **Linux-differential ABI suite (`tests/abi/`, `scripts/compare.sh`):** runs deterministic syscall, VM, signal, epoll, and pipe tests on both Ferrite and host Linux under identical QEMU/KVM settings and diffs stdout line by line.
- **Subsystem smoke & soak suites (`scripts/test-all.sh`, `scripts/soak-desktop.sh`):** exercises ALSA audio, DHCP/DNS/netconsole, ext4/JBD2 crash recovery + `e2fsck`, xHCI USB + HID + Mass Storage, CUDA ABI, 8-CPU SMP chaos under `--features lockdep`, and 24-vCPU desktop soaks.
- **Host-side formal verification (`tools/ferrite-model/`, `scripts/verify-models.sh`, `scripts/verify-parsers.sh`):** exhaustive Loom concurrency models, Kani/CBMC bounded proofs, and parser/CRC32C invariant checks.

---

## Silex: boot-путь

Silex - это вендоренное в репозиторий ядро Ferrite плюс собственный юзерленд (`userland/`, `libc/`) и сцены сборки/проверки в `scripts/`. Дальше - как система доезжает до шелла.

**Initramfs-путь (QEMU `-kernel`, PVH).** `scripts/silex-boot.sh` собирает cpio с бинарниками юзерленда и `/init` и передаёт ядро с initramfs прямо в PVH-вход. Ядро распаковывает архив в tmpfs и делает `execve` `/init` - это aetheris как PID1: монтирует proc, sysfs и devtmpfs, ставит hostname, запускает `/bin/sh` (симлинк на dashell) и перезапускает консоль при выходе, собирает зомби через `wait4`. Режимы сцены: `--test` проверяет boot-путь по serial-логу, `--shell` даёт интерактивную консоль, `--shell-test` гоняет скрипт-проверку шелла в CI.

**Pivot-путь (дисковый корень).** При cmdline `silex-pivot` aetheris монтирует ext4-раздел NVMe из параметра `pivotroot=`, делает `pivot_root` и `execve` `/init2` - dashell становится PID1 уже на дисковом корне. На диске только свои бинарники: ни busybox, ни glibc. Сцена - `scripts/pivot-root-smoke.sh`.

**Сетевая сцена.** `scripts/silex-netboot.sh` поднимает гостевую сеть SLIRP: DHCP, кэширующий DNS aetheris на 127.0.0.1 и `wget` из apis против хостового HTTP-сервера.

**Image-путь (UEFI).** `scripts/mkimage.sh` собирает `silex.img` - GPT-диск из двух файлов: FAT32 ESP (UEFI-загрузчик, ядро, cmdline в `\EFI\ferrite\`) и ext4-раздел с юзерлендом. OVMF передаёт управление загрузчику, тот читает память ACPI и фреймбуфер GOP, уходит через `ExitBootServices` и входит в тот же PVH-вход ядра. В образе aetheris как PID1 читает `/etc/init.conf` (строки `имя: /путь арг`), запускает сервисы и поднимает консольный dashell; без конфига - дефолтная консоль. Проверка - `scripts/image-boot-smoke.sh`, на тегах CI публикует собранный образ.

**Selfhost.** `scripts/selfhost.sh` пакует в initramfs rustc, cargo, rust-lld, линковщик и вендоренные исходники: гость собирает и запускает Rust-программу, затем компилирует само ядро (`cargo build --offline`) внутри Silex и валидирует результат. `scripts/selfhost-userland.sh` собирает в госте юзерленд: kurogane, dashell, apis, aetheris.

## Silex: устройство юзерленда

Юзерленд свой и не использует libc: готовые Rust-библиотеки уровня libc (relibc, rustix) есть, но база своя - маленькая, прозрачная, растёт под нужды Silex.

- **kurogane** (`userland/kurogane/`) - базовая библиотека вместо glibc/musl. Нижний слой - `sys.rs`: `syscall0..6` на inline-asm и константы номеров `nr` (таблица с номерами Linux ABI и обработчиками ядра - [SYSCALLS.md](SYSCALLS.md)). Над ними модули: `io` (файлы, poll, ioctl), `fs` (каталоги, mount, chroot, pivot_root, symlink), `net` (сокеты, sockaddr, DNS-резолвер `dns.rs`), `process` (fork, execve, wait4, pid), `signal` (sigaction со своим SA_RESTORER-трамплином, kill), `stat`, `time`, `termios`, `env`, `errno`. Ошибки - errno через отрицательный возврат в диапазоне `-4095..0`, как в Linux. Бинарники kurogane на `no_std` собираются с базовым x86-64 таргетом (без SIMD-минимума) и одинаково работают на Linux-хосте и в Silex - это проверяют CI-смоуки.
- **dashell** (`userland/dashell/`) - шелл: конвейеры, `&&`/`||`, редиректы, heredoc, задания (`&`, jobs, fg, bg, wait, ^Z), raw-редактор с историей и Tab-дополнением. Гайд по синтаксису и отличиям от POSIX sh - [DASHELL.md](DASHELL.md).
- **apis** (`userland/apis/`) - один busybox-подобный бинарник: 38 апплетов, выбираемых по `argv[0]`, от `cat`/`ls`/`grep` до `wget`, `netcat`, `uname`, `dmesg`. Хост-смоук - `scripts/test-apis.sh`.
- **aetheris** (`userland/aetheris/`) - init и супервизор: PID1 по `/etc/init.conf`, рестарт консоли, `SIGUSR1`/`SIGUSR2` для poweroff/reboot, pivot-сцена и кэширующий DNS-сервер на 127.0.0.1 (модуль `dns_cache.rs`), который раздаёт ответы апстрим-резолвера kurogane.
- **Чужие бинарники.** Незатронутые glibc/musl-бинарники ядро исполняет нативно: PT_INTERP, TLS, robust futex, vDSO. `getaddrinfo` закрывается LD_PRELOAD-шимом (`libc/getaddrinfo.c`), который указывает на DNS-кэш aetheris; в selfhost-сцене внутри Silex работают rustc и cargo.
