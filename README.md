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
| userland/aetheris/ | будущий init системы, каркас с smoke-проверкой |
| tests/ | регрессионные тесты ABI, звук, бенчмарки |
| tools/ferrite-model/ | модели Loom и формальные проверки |
| third_party/smoltcp/ | форк smoltcp с ограничением частоты neighbor discovery |
| scripts/ | сборка, запуск в QEMU, дымовые тесты |
| docs/ | архитектура, тестирование, роадмап |

## Сборка

Нужен Linux x86_64 с qemu-system-x86_64, busybox, gcc, cpio и lld. Версия Rust пиннута в rust-toolchain.toml, rustup подхватит её сам.

```sh
cargo build --release
```

Готовый файл: target/x86_64-unknown-none/release/ferrite. Загрузчик собирается отдельно:

```sh
cargo build --release --manifest-path loader/Cargo.toml
```

Обе сборки, smoke userland и boot-smoke в QEMU проверяются в CI при каждом пуше.

## Userland

Пользовательский мир Silex свой, на Rust. Ядро остаётся совместимым с Linux ABI, поэтому чужие статические бинарники по-прежнему запускаются, но наши программы libc не используют.

- userland/kurogane - базовая библиотека вместо glibc и musl. Прямые системные вызовы Linux ABI из Rust через инструкцию syscall, поверх них безопасный API: файлы и директории (getdents64, mount, chdir, chroot, mkdir, pivot_root), процессы (fork, execve, wait4), сигналы с собственным SA_RESTORER-трамплином вместо трамплина libc, nanosleep, errno, разбор argv. Части std замещаются по мере роста.
- userland/aetheris - init системы. Точка входа _start без crt, разбор argv, как PID 1 монтирует proc, sysfs и devtmpfs, игнорирует сигналы завершения, запускает /bin/sh и перезапускает его, собирая зомби через wait4. Режим --init-test проверяет сигналы, readdir и execve и выходит с кодом 0, режим --smoke гоняет полный набор, включая nanosleep, на любом Linux-хосте. При cmdline silex-pivot init монтирует ext4-устройство из параметра pivotroot=, делает pivot_root в него и запускает /init уже с настоящего корня.

Готовые Rust-библиотеки уровня libc существуют (relibc, rustix), но базу делаем свою: она маленькая, прозрачная и растёт ровно под нужды Silex.

Сборка и smoke на любой Linux-машине, ядро Silex для этого не нужно:

```sh
cd userland/aetheris
cargo build --release
./target/x86_64-unknown-none/release/aetheris --smoke
./target/x86_64-unknown-none/release/aetheris --init-test
```

## Boot с aetheris

scripts/silex-boot.sh собирает минимальный initramfs, где /init это aetheris, и грузит ядро в QEMU. Режим --test передаёт cmdline silex-test: init монтирует файловые системы, гоняет проверки и выходит, скрипт сверяет серийный лог с ожидаемыми строками, включая 'init exited with status 0x0' от ядра. Режим --shell добавляет в initramfs busybox и оставляет интерактивный шелл на serial-консоли. Режим --shell-test прогоняет тот же путь в CI: в serial подаются команды, проверяются вывод шелла и его перезапуск после exit.

```sh
scripts/silex-boot.sh --test
scripts/silex-boot.sh --shell
scripts/silex-boot.sh --shell-test
scripts/pivot-root-smoke.sh
```

Таймер: ядро программирует LAPIC в режиме TSC-deadline, а на CPU без этого режима или с параметром timer=periodic переходит в periodic с калибровкой частоты счётчика по TSC. Под QEMU TCG срабатывает второй путь, поэтому nanosleep и вытесняющая планировка в госте работают и там, что boot-тест и проверяет: сон, вытеснение четырёх крутящихся задач и сбор сирот и зомби PID 1 под нагрузкой. scripts/pivot-root-smoke.sh дополнительно грузит гостя с initramfs, монтирует ext4-раздел NVMe, делает pivot_root и запускает /init уже с настоящего корня вместо рамдиска.

## Запуск

Скрипты апстрима поднимают ядро в QEMU с готовым initramfs. ./scripts/compare.sh гоняет дифференциальный набор тестов против Linux, ./scripts/ferrite-vm.sh грузит гостя без диска. Полный список с флагами - в docs/TESTING.md.

## Статус

Ядро экспериментальное. Защит от side-channel атак нет, изоляции пользователей нет, поэтому недоверенный код в нём запускать нельзя. NVMe по умолчанию монтируется только на чтение, запись открывается параметром nvme.rw= с явным указанием раздела или серийника. Подробности в docs/ и kernel/src/nvme/policy.rs.

## Откуда ядро

Ядро Ferrite написано Aleksey Smolenchuk и живёт здесь: https://github.com/lxe/ferrite. Лицензия MIT, текст в LICENSE. Документация ядра сохранена в docs/.
