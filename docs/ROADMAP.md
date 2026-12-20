# Роадмап Silex

Ядро вендорено из ferrite и ведёт свою жизнь там: вехи верификации M1-M3 (typed uapi, разделение TCB, sleeping locks) закрыты, Kani и Verus в работе, план и принципы - у апстрима. Этот документ про то, что отличает Silex: юзерленд, сборка, релизы и документация.

## Точка старта

- Ядро (около 64 тысяч строк): ext4 с jbd2, NVMe с write-fence, USB xHCI/HID/MSC/UVC, звук, сеть virtio-net и igc поверх smoltcp, DHCP, DRM, NVIDIA OpenRM, SMP, seccomp, namespaces, kexec, vDSO.
- Юзерленд (около 7 тысяч строк): kurogane, dashell, apis, aetheris.
- CI: сборка ядра и загрузчика, smoke юзерленда на хосте, boot smoke и pivot-root smoke в QEMU.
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

- aetheris читает /etc/init.conf: список сервисов и аргументы, throttle перезапуска уже есть.
- Готовность: шелл запускается из конфига, код init про конкретные сервисы ничего не знает.

## Веха 5. Самосборка юзерленда

- cargo в госте уже есть, ядро им собирает себя. Следующий шаг: kurogane, dashell и apis собираются внутри Silex и проходят smoke в госте.
- Готовность: boot smoke гоняет юзерленд, собранный в госте.

## Веха 6. Документация

- Таблица системных вызовов kurogane с номерами Linux ABI.
- Гайд по скриптам dashell: синтаксис и отличия от POSIX sh.
- docs/ARCHITECTURE.md дополняется boot-путём Silex и устройством юзерленда.

## Правила

- Артефакты сборки в git не попадают, target/ игнорируется целиком.
- Фича юзерленда идёт со smoke-тестом, который запускается на Linux-хосте.
- Роли зафиксированы: kurogane — libc для своих утилит (apis, dashell, aetheris), glibc — слой для чужого софта. Ядро с Linux ABI (208 syscall-ов в dispatch) и getaddrinfo-шимом тянет и статические, и динамические glibc-бинарники: для последних нужен PT_INTERP в execve (уже есть), TLS через CLONE_SETTLS, robust futex и getrandom; glibc кладётся на гостевой диск, kurogane из юзерленда не уходит.
