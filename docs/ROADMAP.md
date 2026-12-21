# Роадмап Silex

Ядро вендорено из ferrite и ведёт свою жизнь там: вехи верификации M1-M3 (typed uapi, разделение TCB, sleeping locks) закрыты, Kani и Verus в работе, план и принципы - у апстрима. Этот документ про то, что отличает Silex: юзерленд, сборка, релизы и документация.

## Точка старта

- Ядро (около 64 тысяч строк): ext4 с jbd2, NVMe с write-fence, USB xHCI/HID/MSC/UVC, звук, сеть virtio-net и igc поверх smoltcp, DHCP, DRM, NVIDIA OpenRM, SMP, seccomp, namespaces, kexec, vDSO.
- Юзерленд (около 7 тысяч строк): kurogane, dashell, apis, aetheris.
- CI: сборка ядра и загрузчика, smoke юзерленда на хосте, boot/pivot/image-boot сцены в QEMU, selfhost-userland (юзерленд собирается в госте).
- Бенчмарки против Linux в bench/userland-gauntlet.
- Ядро собирает себя в госте QEMU, scripts/selfhost.sh.
- silex.img собирается scripts/mkimage.sh и грузится в QEMU под OVMF (scripts/image-boot-smoke.sh); релизный job в CI публикует образ по тегу v*.

## Веха 1. Паритет юзерленда

- dashell: операторы && и ||, heredoc, встроенные test и [, задания jobs/fg/bg и wait со стопом по ^Z — сделаны. Дальше: мелкий POSIX-паритет по мере надобности.
- apis: ln, chmod, date, sleep, sort, uniq, df, du, find, xargs, kill, pidof, netcat (TCP-клиент и -l по kurogane::net), wget, uname и dmesg (чтение кольца лога ядра через /proc/kmsg и syslog(2)) сделаны, каждый со smoke-строкой в CI.
- kurogane: mmap и brk, munmap, poll и select, флаги у pipe2; попутно добавились link, symlink, readlink, chmod, statfs и kill. Сетевой слой готов: socket, bind, listen, accept, connect, send/recv с адресами, socketpair, shutdown, sockopt, sockaddr-структуры и inet_pton/ntop; nettest гоняет TCP/UDP loopback на хосте и в госте.
- Готовность: новые функции прикрыты хост-тестами, сцены scripts/silex-boot.sh растут вместе с кодом.

## Веха 2. Сеть в юзерленде

- kurogane: socket, bind, listen, accept, connect, sendto, recvfrom для AF_UNIX и AF_INET, poll с PollFd, IP_ADD/DROP_MEMBERSHIP с IpMreq.
- DNS-резолвер в kurogane::dns: имена из /proc/net/pnp (гость) или /etc/resolv.conf (хост), UDP-запрос A на :53 c poll-таймаутом, парс ответа с компрессией имён.
- apis: netcat готов — дуплекс через poll без fork (stdin↔socket, полузакрытие SHUT_WR), имена резолвятся через kurogane::dns. wget готов — HTTP/1.0 GET, Content-Length и усечение, poll-таймауты, тело в файл, 404 даёт rc 1.
- DNS-кэш в aetheris: init пишет /etc/resolv.conf на 127.0.0.1 и форкает кэш — таблица на 16 записей с TTL из ответа, апстримы из /proc/net/pnp (сам себя не форвардит), промахи через kurogane::dns::query4_ttl; hit/miss видны в серийном логе.
- libc/getaddrinfo.c — getaddrinfo-совместимый shim для glibc-гостей (LD_PRELOAD или /etc/ld.so.preload): A-запросы UDP в кэш aetheris, numeric-хосты и NULL-узлы без запроса, IPv6/именованные сервисы и недоступный кэш — эскалация в настоящий getaddrinfo через RTLD_NEXT; gethostbyname поверх того же пути. Три отдельных malloc'а на узел, поэтому glibc freeaddrinfo работает без переопределения.
- Ядро: multicast-кадры лупятся локально (is_mcast_frame в Tx::consume), join группы через sockopt; nettest гоняет UDP multicast loopback и DNS на хосте и в госте.
- Готовность: nc соединяет два процесса на хосте и в госте; wget забирает файл с хоста в госте (сцена silex-netboot.sh с SLIRP), кэш отвечает из таблицы на второй запрос.

## Веха 3. Релизы и образ диска

- scripts/mkimage.sh собирает silex.img: GPT, ESP с loader.efi (\EFI\BOOT\BOOTX64.EFI), ядром и cmdline в \EFI\ferrite, ext4-раздел с aetheris, dashell и apis — сделано. Без root: FAT и ext4 собираются отдельными файлами и вкатываются dd на свои офсеты; mke2fs -d требует явного extents (иначе ядро отвечает EOPNOTSUPP на legacy-иноды).
- Сцена scripts/image-boot-smoke.sh грузит образ под OVMF: loader читает ядро с ESP по PVH, ядро монтирует /dev/nvme0n1p2 (GPT-партиции в blk::scan_partitions), aetheris как init, shell с диска — CI job image-boot гоняет её на каждый пуш.
- Релизный job по тегу v*: пересобирает образ, прогоняет boot-check и публикует silex.img в GitHub Releases.
- Версия в /proc/version несёт git-хеш сборки (FERRITE_GIT_HASH в build.rs).
- Готовность: образ грузится в QEMU под OVMF; загрузка на железе с UEFI — проверка к тегу v0.1.

## Веха 4. init из конфига

- aetheris читает /etc/init.conf: строка `name: /path args...`, '#' и пустые строки пропускаются, максимум 4 сервиса и 4 слова на сервис. Супервизор растит всех, reapит через wait4(-1), рестартует с throttle 500 мс и останавливает сервис после 5 выходов быстрее 2 c — 'svc NAME stopped after 5 fast exits'.
- Без конфига — дефолтный сервис console: /bin/sh -i, старое поведение сохранено. Код init про конкретные сервисы ничего не знает: шелл приходит из конфига.
- Хост-smoke: aetheris initconf-test PATH (scripts/test-initconf.sh — парс и одноразовый запуск сервисов). Гостевая проверка в image-boot: greeter и fastfail дожимают throttle до остановки, exit консоли респавнится, перезапущенный шелл отвечает RESPAWN_OK.
- Готовность: шелл запускается из конфига, код init про конкретные сервисы ничего не знает.

## Веха 5. Самосборка юзерленда

- scripts/selfhost-userland.sh: rustc + cargo + rust-lld + none-std в initramfs (linux-gnu std не возим — он нужен только под glibc-таргет), userland-исходники на /src. В госте cargo build --offline собирает kurogane, dashell, apis и aetheris — rc=0, kurogane за ~14 c.
- Собранные в госте бинарники проходят smoke там же: dashell -c echo SELFHOST_DASHELL_OK, apis uname -r → 7.3.6-ferrite, aetheris --smoke → smoke ok. glibc-нативность подтверждена в деле: rustc и cargo — динамические glibc-бинарники, ядро грузит их нативно (PT_INTERP + /lib64/ld-linux, TLS через CLONE_SETTLS и robust futex уже на месте — 218, 273/274, 318, arch_prctl 158).
- CI job selfhost-userland гоняет сборку на каждый пуш.
- Готовность: boot smoke гоняет юзерленд, собранный в госте.

## Веха 6. Документация

- docs/SYSCALLS.md - таблица всех 63 nr-обёрток kurogane с номерами Linux ABI, функциями по модулям и обработчиками ядра (fast-path и inline-обработчики помечены), плюс список из 184 номеров, обработанных ядром без обёртки - путь чужих glibc/musl-бинарников. Документ регенерируется scripts/gen-syscalls-doc.py из sys.rs, модулей kurogane и dispatch ядра; генератор валидирует: каждый nr-номер обязан быть в dispatch, иначе падает.
- docs/DASHELL.md - гайд: режимы (интерактив, -c, -i, скрипт из файла), синтаксис (пайпы, &&/||, редиректы, heredoc, фон), подстановки $VAR/$? и кавычки, 13 builtins, операторы test/[, задания и ^Z, raw-редактор с историей и Tab-дополнением, отличия от POSIX sh - без if/for/функций, command substitution, глобов и арифметики; $VAR в двойных кавычках не раскрывается.
- docs/ARCHITECTURE.md дополнен Silex-частями: boot-путь (initramfs-PVH, pivot на ext4 NVMe, SLIRP-сеть, OVMF+loader для silex.img, selfhost ядра и юзерленда) и устройство юзерленда (kurogane как libc, dashell, apis, aetheris, чужие glibc-бинарники и getaddrinfo-шим).
- README.md приведён к текущему CI (10 джоб: хост-смоуки, boot/shell/netboot/dns-shim/pivot/image-boot/selfhost-userland/release), добавлен image-путь mkimage.sh/image-boot-smoke.sh и ссылки на новые доки.
- Готовность: новичок по README и docs собирает ядро, грузит silex-boot --test или silex.img под OVMF и попадает в dashell; документация регенерируется из кода, а не пишется руками.

## Веха 7. AHCI - done

- kernel/src/ahci.rs: драйвер AHCI (PCI class 010601) на blk-интерфейсе - PCI enum, BAR5 ABAR, init порта (CLB/FB, SERR clear), polling вместо MSI, слот 0 на порт. DMA-память через frame::alloc_pages с bounce-страницей на порт: heap-аллокации для устройства DMA не адресуемы, паттерн как у nvme.
- Подтверждённая по исходникам QEMU раскладка command header/FIS: opts u16 - CFL в битах 0..4, WRITE = 1<<6; prdtl u16 по смещению 2; CTBA u64 по смещению 8; C-бит H2D FIS = 0x80 (байт 1); device-регистр - байт 7 FIS (не 11!); AHCI_SG = u64 addr, u32 rsv, u32 flags_size (size-1 в битах 0..21, I бит 31).
- Работает: IDENTIFY DEVICE (ёмкость из слов 60-61 LBA28 и 100-103 LBA48), регистрация sda/sdb через blk::register_named, READ/WRITE DMA EXT с bounce-буфером, GPT-скан партиций поверх AHCI, flush = ATA FLUSH CACHE EXT, write-fence через write_blocks_fua (default blk-трея).
- Сцена scripts/ahci-boot-smoke.sh: q35 + ich9-ahci + ide-hd, pivot_root в ext4 sda, dashell+apis с диска, dmesg/echo/cat/wc/ls/rm проверки - локально PASS; CI-job boot-ahci в .github/workflows/build.yml.

## Веха 8. Гипервизор для драйверов (Shizoley) - в работе, шаги 1-4 done

Идея: тяжёлые GPU-драйверы (amdgpu) не портируются в no_std-ядро напрямую. Вместо порта - перенести гипервизор VT-x из mel0k1/Shizoley (kernel/src/vmx.rs, около 2000 строк Rust: VMCS-сетап с MSR-фиксами, EPT с 2 MiB-страницами, invept/invvpid, preempt timer, posted interrupts с PIR/vAPIC, эмуляция rdmsr/wrmsr) и запускать под ним минимального гостя Linux, в котором работает только amdgpu и ничего больше.

- Гипервизор прикрепляется где-то в ядре как модуль: PCI-устройство отделяется от хоста (механизм PCI_BLOCKLIST уже есть), BAR-ы гостю пробрасываются через guest_mmio_map, прерывания через guest_pi/posted interrupts, устройства - через guest_device_attach/detach; управление гостем (guest_create, guest_map, guest_mode, vcpu_run) идёт из Silex-ядра.
- Гость: bzImage + initramfs из одного init и модуля amdgpu, консоль через порт-IO exits в serial Silex; остальной Linux-мир не нужен.
- Взаимодействие хост-гость: execbuf-подобные запросы в гостя через общую память, готовый кадр обратно через разделяемый scanout-буфер. ВАЖНО (проверено на QEMU 10.0.13): TCG в QEMU НЕ умеет VMX ни в 8.2+, ни в 10.x - "TCG doesn't support requested feature: CPUID.01H:ECX.vmx"; smoke возможен только с KVM или на железе с VT-x, в TCG-сцене ядро проверяет graceful-ветку probe.
- Первый шаг (done): kernel/src/shizoley.rs - vmx.rs vendor'ен и адаптирован: caps->guest id, Paparaci memory->mm/frame (+shim alloc_frames_aligned через buddy order), task::Process->kthread-супервизор, uar-копии->ядровые буферы, iommu::Domain заглушен (Option<()>), spin::Once/Mutex->crate::sync + AtomicBool, added x86_64 crate для MSR/PhysFrame/Cr. PIO-выходы advance-rip в ядре (VM_EXIT_INSTRUCTION_LEN), vcpu_run принимает ядровой ctl-буфер (192B: flags/inj/err/len/rip/rsp/cr3/gprs). kmain: shizoley::init() + cmdline-флаг shizoley-test -> kthread selftest: guest_create(16), guest_mode (long mode), identity-map 1GiB 2MiB-листами, прошивка "mov dx,0x3f8; mov al,c; out" -> PIO exits -> SELFTEST PASS/FAIL -> power::poweroff. Гость стартует straight into long mode (apply_long_mode: IA-32e entry, CS 0xA09B, EFER 0x500).
- Шаг 2 (done): bzImage-загрузчик гостя - guest_bzimage_boot парсит setup header (HdrS, setup_sects, min_alignment, cmdline_size), раскладывает boot_params 4K + cmdline 4K + compressed blob (2M-aligned) + initrd в гостевую RAM, заполняет cmd_line_ptr/ramdisk_*/loader_type и стартует decompressor прямо в long mode: entry = blob + 0x200 (startup_64), rdi = boot_params, identity-map 1GiB 2MiB-листами. guest_pio_run зеркалит гостевой earlyprintk (PIO 0x3F8 exits) в klog; PASS по "Booting the kernel". cmdline: shizoley-guest=/boot/bzImage shizoley-initrd=... shizoley-cmd="..." [+shizoley-poweroff] - kthread грузит образы из корневой fs (путь к гостевому Linux+amdgpu - на железе).
- Шаг 3 (done): MSI/MSI-X проброс v1 - guest_msix_arm защищает страницы MSI-X таблицы EPT-листами без W; EPT-violation в окне таблицы ставит monitor-trap flag (PROC_CTLS bit14) и временно разрешает запись, гостевой store уходит в реальную таблицу устройства, следующий MTF-exit читает entry, при unmasked - alloc_msi_ctx + host_msix_route перепрограммирует host entry (irq::msi_message), обработчик msix_irq инжектит гостевой вектор через pending_irq. Требует attach устройства к iommu-домену (гость видит config-space через PIO-CF8/CFC напрямую). USB wifi-свистки не пробрасываются (нет xHCI assignment) - только PCIe NIC/wifi через device_attach; честная пометка в роадмапе.
- Шаг 4 (done): iommu-домен - vendor vtd.rs (645 строк VT-d из Shizoley): DRHD-юниты из bootinfo::dmar_units (acpi DMAR), queued invalidation, root/context tables, Domain::map/attach/detach + identity-map хост-домена; kmain вызывает vtd::init(bi.rsdp, ram) после disable_vtd_pmr. guest_device_attach зеркалит гостевую RAM в домен и привязывает device; guest_mmio_map требует attach. execbuf/scanout - guest_shm_attach резервирует ring+scanout в хвосте гостевой RAM (magic "SHEX", head/tail), execbuf_poll сливает сообщения после vmmcall, scanout_blit копирует кадр в host fb; vmcall-обработка в супервизор-лупе.
- Сцена scripts/shizoley-smoke.sh: mini-cpio (busybox /init), qemu q35, KVM-путь = полный selftest (PASS по "shizoley: SELFTEST PASS"), TCG-путь = graceful probe (PASS по "probe: not supported" + "[iommu]"), ядро само выключается по shizoley-poweroff. CI-job boot-shizoley. Регрессия: ahci-сцена PASS с тем же ядром. mkimage кладёт shizoley-test в cmdline образа - самотест стартует на каждом железном boot (без poweroff, безопасно).
- Веха 8, шаг 5 (done): гостевой Linux + amdgpu в поставке. scripts/mkguest-initramfs.sh скачивает Alpine (minirootfs + linux-lts 7.3.10 + linux-firmware-amdgpu), собирает initramfs (cpio newc + gzip, скрипт scripts/makecpio.py) из amdgpu.ko с зависимостями (скрипт scripts/gen-modules-dep.py, closure-срезка 3724 -> 1 модуля) и firmware; /init гостя монтирует proc/sys/dev, пробует modprobe amdgpu, оставляет shell на ttyS0. guest_boot_kthread понимает shizoley-attach=auto|BB:DD.F: авто-поиск AMD VGA (vendor 0x1002, class 03), attach к iommu-домену, мапинг всех mem-BAR, MSI-X arm. silex.img: rootfs 96 MiB с /boot/guest/{bzImage,initrd.img} и cmdline-аргументами. Проверено в TCG: образ грузится, самотест и гостевой boot отрабатывают graceful-skip.
- Веха 8, шаг 6 (done): ISO-поставка (scripts/mkiso.sh + scripts/makeiso.py - собственный ISO9660 writer с El Torito EFI boot catalog, без xorriso). EDK2 не монтирует ISO9660 как SimpleFileSystem, поэтому loader/src/iso.rs читает CD напрямую через BlockIo (PVD, директории, чанковые чтения 1 MiB, имена без ';'1'); порядок: ESP-файлы сначала, затем ISO-фоллбек. iso-boot-smoke.sh: OVMF -> El Torito -> loader (kernel 4MB + initramfs 59MB с ISO, 91 MB/s) -> live BusyBox shell -> shizoley graceful; ISO BOOT OK. CI-job iso-boot собирает guest-initramfs и бутит ISO; release job публикует silex.img + silex.iso.
- Готовность: гость-линукс в QEMU видит GPU через amdgpu, Silex получает кадр через гостя. Осталось: полный selftest + bzImage-гость на железе (TCG VMX невозможен), guest bzImage+amdgpu-initramfs на ESP, VT-d interrupt remapping для posted-interrupt MSI (v1 - host-vector routing с entry injection), USB-проброс (xHCI assignment) - отдельно. ФАКТ: qemu -kernel + -accel kvm грузит ядро так, что serial остаётся немым до busybox из initramfs - сцена держит TCG-only, KVM-multiboot дебажить на KVM-хосте отдельно (boot через loader.efi под OVMF на KVM - альтернативный путь).

## Правила

- Артефакты сборки в git не попадают, target/ игнорируется целиком.
- Фича юзерленда идёт со smoke-тестом, который запускается на Linux-хосте.
- Роли зафиксированы: kurogane — libc для своих утилит (apis, dashell, aetheris), glibc — слой для чужого софта. Ядро с Linux ABI (208 syscall-ов в dispatch) и getaddrinfo-шимом тянет и статические, и динамические glibc-бинарники: для последних нужен PT_INTERP в execve (уже есть), TLS через CLONE_SETTLS, robust futex и getrandom; glibc кладётся на гостевой диск, kurogane из юзерленда не уходит.
