# Silex

Операционная система на ядре Ferrite. Ядро написано на Rust, целится в x86_64 и понимает Linux ABI напрямую: стандартные бинарники под Linux (glibc и musl) запускаются без своей libc и без переписывания. Ядро работает с ext4, NVMe, сетью, USB, звуком и NVIDIA GPU через OpenRM, грузит Wayland-окружение и в QEMU компилирует собственное ядро.

Маскот - пчела.

```text
⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⢀⢠⡲⠝⡧⢧⠄
⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⡀⠔⢁⢏⡖⠅⣲⣋⠆
⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⣠⣎⠄⠊⠀⡌⠄⡞⡱⠁⠀
⠐⡨⠋⢕⡀⠀⣀⣀⣀⣴⠾⡻⠥⠀⢒⠈⣩⡾⠚⠁⠀⠀
⠜⠀⢀⣾⡿⡮⠃⣡⡾⠕⣊⣗⠠⠝⠒⠉⠀⠀⠀⠀⠀⠀
⠀⠀⠈⣝⣗⡁⠀⠟⠂⢩⡻⠤⡉⢢⡀⠀⠀⠀⠀⠀⠀⠀
⠀⠀⢀⣠⢺⣼⣠⣄⣦⣼⠃⢀⣸⢿⢑⡀⠀⠀⠀⠀⠀⠀
⠀⢠⠟⠀⣾⠀⠀⠘⢗⣿⡶⠋⢁⣠⢿⢡⠀⠀⠀⠀⠀⠀
⠀⠹⡄⠀⢿⡀⠀⠀⢠⠟⡧⠾⠛⠉⢀⣾⠀⠀⠀⠀⠀⠀
⠀⠀⠀⠀⠀⢻⠂⢠⡿⠀⠙⣧⡔⢊⡡⡻⠀⠀⠀⠀⠀⠀
⠀⠀⠀⠀⠀⠞⠀⡎⠀⠀⠀⠈⠙⠳⣾⠃⠀⠀⠀⠀⠀⠀
```

<img src="assets/mascot.jpg" width="420" alt="маскот silex, жёлтая пчела на чёрном фоне">

## Что внутри

Ядро вендорено в этот репозиторий, каталоги те же, что у апстрима.

| Каталог | Содержимое |
|---|---|
| kernel/ | no_std ядро на Rust: arch, mm, task, fs, syscall, net, nvme, usb, sound, drm, nvidia |
| loader/ | UEFI-загрузчик, передаёт управление ядру через PVH |
| vdso/ | vDSO: clock_gettime, gettimeofday, time, getcpu, getrandom |
| userland/kurogane/ | базовая библиотека вместо glibc и musl: сырые syscall и safe API |
| userland/dashell/ | шелл системы: пайпы, редиректы, скрипты, история, Tab-дополнение |
| userland/apis/ | один бинарник вместо busybox: 38 апплетов по argv[0], от ln и df до wget, netcat, uname и dmesg |
| userland/aetheris/ | init системы: ФС, hostname, рестарт шелла, poweroff, pivot_root |
| tests/ | регрессионные тесты ABI, звук, бенчмарки |
| tools/ferrite-model/ | модели Loom и формальные проверки |
| third_party/smoltcp/ | форк smoltcp с ограничением частоты neighbor discovery |
| scripts/ | сборка, запуск в QEMU, дымовые тесты |
| docs/ | архитектура, тестирование, роадмап, таблица syscall-ов kurogane, гайд по dashell |

## Сборка

Нужен Linux x86_64 с qemu-system-x86_64, busybox, gcc, cpio и lld. Версия Rust пиннута в rust-toolchain.toml, rustup подхватит её сам.

```sh
cargo build --release
```

Готовый файл: target/x86_64-unknown-none/release/ferrite. Загрузчик собирается отдельно:

```sh
cargo build --release --manifest-path loader/Cargo.toml
```

CI при каждом пуше собирает ядро, загрузчик и весь юзерленд, гоняет хост-смоуки (aetheris, apis, kurogane net, dashell в обычном и интерактивном режимах), а в QEMU - boot, shell, netboot, dns-shim, pivot-root, загрузку собранного silex.img под OVMF и selfhost-сборку юзерленда в госте. На тегах джоба release собирает silex.img, проверяет его загрузку и публикует артефактом.

## Userland

Пользовательский мир свой, на Rust, без libc. Номера системных вызовов, errno и поведение у kurogane совпадают с Linux ABI, поэтому её бинарники одинаково работают в Silex и на обычном Linux, что и проверяют CI-смоуки на хосте.

- userland/kurogane - syscall-обёртки и safe API поверх них: файлы и каталоги, mount и chroot, pivot_root, fork, execve, wait4, сигналы со своим SA_RESTORER-трамплином, stat и fstat, termios, env, разбор argv. Таблица вызовов с номерами Linux ABI - docs/SYSCALLS.md.
- userland/dashell - шелл: конвейеры через pipe и dup2, перенаправления >, >> и <, фон &, расширения $VAR и $?, встроенные cd, pwd, echo, env, export, exit, скрипты из файла и режим -c. В терминале raw-режим: история на 32 команды, стрелки и backspace, Ctrl-C, Tab-дополнение с общим префиксом и списком. Полный гайд - docs/DASHELL.md.
- userland/apis - busybox в одном бинарнике: cat, ls, ps, grep, head, tail, wc, mkdir, touch, rm, cp, mv, echo, env, sync, free, uptime, poweroff, reboot. uname печатает поля uname(2) (-a/-s/-n/-r/-v/-m/-o), dmesg читает кольцевой буфер лога ядра из /proc/kmsg или через syslog(2) (syscall 103), с -c очищает буфер. Апплет выбирается по argv[0], тесты идут через scripts/test-apis.sh.
- userland/aetheris - init: монтирует proc, sysfs и devtmpfs, ставит hostname из /etc/hostname, запускает /bin/sh и перезапускает его, собирает зомби через wait4. SIGUSR1 выключает питание, SIGUSR2 перезагружает. При cmdline silex-pivot монтирует ext4-раздел из параметра pivotroot= и делает pivot_root на него. В образе PID1 читает /etc/init.conf (строки "имя: /путь арг"), запускает сервисы и при пустом конфиге поднимает дефолтную консоль; встроенный DNS-кэш слушает 127.0.0.1 и раздаёт ответы апстрим-резолвера kurogane.

Готовые Rust-библиотеки уровня libc есть (relibc, rustix), но базу делаем свою: она маленькая, прозрачная и растёт ровно под нужды Silex.

Smoke юзерленда не требует ядра Silex:

```sh
cd userland/aetheris
cargo build --release
./target/x86_64-unknown-none/release/aetheris --smoke
./target/x86_64-unknown-none/release/aetheris --init-test
```

## Запуск

scripts/silex-boot.sh собирает initramfs и грузит ядро в QEMU. Режим --test проверяет boot-путь по serial-логу, --shell даёт интерактивный шелл на serial-консоли, --shell-test гоняет тот же набор в CI. scripts/pivot-root-smoke.sh грузит гостя с дискового ext4-корня на NVMe, на диске только свои бинарники, ни busybox, ни других чужих.

```sh
scripts/silex-boot.sh --test
scripts/silex-boot.sh --shell
scripts/silex-boot.sh --shell-test
scripts/pivot-root-smoke.sh
scripts/silex-netboot.sh --test
```

Второй путь - образ: scripts/mkimage.sh собирает silex.img (GPT с ESP и ext4-разделом, UEFI-загрузчик + ядро + свои бинарники), scripts/image-boot-smoke.sh грузит его под OVMF и проверяет smoke по serial-логу.

./scripts/compare.sh гоняет дифференциальные тесты ABI против Linux, ./scripts/ferrite-vm.sh грузит гостя без диска. Полный список с флагами - в docs/TESTING.md.

## Статус

Ядро экспериментальное. Система однопользовательская, поэтому изоляции пользователей в ней нет и не планируется: недоверенный код в ней запускать нельзя. Защит от side-channel атак нет. NVMe по умолчанию монтируется только на чтение, запись открывается параметром nvme.rw= с явным указанием раздела или серийника. Подробности в docs/ и kernel/src/nvme/policy.rs.

## Откуда ядро

Ядро Ferrite написано Aleksey Smolenchuk и живёт здесь: https://github.com/lxe/ferrite. Лицензия MIT, текст в LICENSE. Документация ядра сохранена в docs/.
