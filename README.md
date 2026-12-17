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
| userland/dashell/ | шелл системы на kurogane: пайпы, редиректы, встроенные команды |
| userland/apis/ | один бинарник вместо busybox: апплеты cat, echo, env, ls, ps, poweroff выбираются по argv[0] |
| userland/aetheris/ | init системы: ФС, hostname, рестарт шелла, poweroff по сигналу, pivot_root |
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

Обе сборки, smoke userland и apis, интерактивный smoke dashell и boot-smoke в QEMU проверяются в CI при каждом пуше.

## Userland

Пользовательский мир Silex свой, на Rust. Ядро остаётся совместимым с Linux ABI, поэтому чужие статические бинарники по-прежнему запускаются, но наши программы libc не используют. kurogane держит ту же традицию: номер системного вызова, errno и поведение совпадают с Linux ABI, поэтому собранные с ней бинарники одинаково работают и в Silex, и на обычном Linux, что и проверяют smoke-тесты CI на хосте.

- userland/kurogane - базовая библиотека вместо glibc и musl. Прямые системные вызовы Linux ABI из Rust через инструкцию syscall, поверх них безопасный API: файлы и директории (getdents64, mount, chdir, chroot, mkdir, pivot_root), процессы (fork, execve, wait4), сигналы с собственным SA_RESTORER-трамплином вместо трамплина libc, nanosleep, errno, разбор argv, stat, fstat и lstat с раскладкой структуры под Linux x86_64, termios через ioctl, isatty, setsid, setpgid и reboot. Части std замещаются по мере роста.
- userland/dashell - шелл системы. Точка входа без crt, токенизатор с кавычками и экранированием, встроенные cd, pwd, echo, env, export, exit и version, запуск внешних команд с поиском по PATH, конвейеры через pipe и dup2, перенаправления >, >> и <, фон через &, расширения $VAR и $?, код возврата последней команды. Промпт работает в raw-режиме терминала, где байты приходят сразу, без построчной обработки: редактирование стрелками и backspace, Ctrl-A, Ctrl-E, Ctrl-U и Ctrl-W, удаление символа под курсором, история до 32 команд, Ctrl-C печатает новый промпт. Tab дополняет слово: первый кандидат дописывается целиком, каталог получает слеш, несколько кандидатов сначала сжимаются в общий префикс, а по второй Tab печатаются списком. На время внешних команд терминал возвращается в обычный режим, чтобы дочерние программы получали привычный построчный ввод. Собирается на kurogane и работает и в госте Silex, и на Linux-хосте.
- userland/apis - утилиты системы, собранные в один бинарник: по имени из argv[0] или первому аргументу он работает как cat, echo, env, ls, ps, poweroff или reboot, есть и явный вызов apis version. cat читает файлы или stdin, ls печатает имена по одному или с деталями по -l, ps перечисляет процессы из /proc с состоянием и родителем, poweroff и reboot вызывают reboot(2). echo печатает аргументы через пробел, понимает -n без перевода строки и -e с экранированием: управляющие символы, восьмеричные и шестнадцатеричные байты. env без аргументов печатает окружение, а с командой запускает её с изменённым окружением: присваивания VAR=значение, -i с пустым окружением, -u имя для удаления переменной, поиск команды идёт по PATH. Библиотека та же, kurogane, поэтому бинарник одинаково работает в госте Silex и на Linux-хосте.
- userland/aetheris - init системы. Точка входа _start без crt, разбор argv, как PID 1 монтирует proc, sysfs и devtmpfs, игнорирует сигналы завершения, ставит hostname из /etc/hostname или silex через sethostname(2), запускает /bin/sh и перезапускает его с паузой в полсекунды, собирая зомби через wait4 и переживая EINTR. SIGUSR1 выключает питание через reboot(2), SIGUSR2 перезагружает. Режим --init-test проверяет сигналы, readdir и execve и выходит с кодом 0, режим --smoke гоняет полный набор, включая nanosleep, на любом Linux-хосте. При cmdline silex-pivot init монтирует ext4-устройство из параметра pivotroot=, делает pivot_root в него и запускает /init уже с настоящего корня.

Готовые Rust-библиотеки уровня libc существуют (relibc, rustix), но базу делаем свою: она маленькая, прозрачная и растёт ровно под нужды Silex.

Сборка и smoke на любой Linux-машине, ядро Silex для этого не нужно:

```sh
cd userland/aetheris
cargo build --release
./target/x86_64-unknown-none/release/aetheris --smoke
./target/x86_64-unknown-none/release/aetheris --init-test
```

## Boot с aetheris

scripts/silex-boot.sh собирает минимальный initramfs, где /init это aetheris, и грузит ядро в QEMU. Режим --test передаёт cmdline silex-test: init монтирует файловые системы, гоняет проверки и выходит, скрипт сверяет серийный лог с ожидаемыми строками, включая 'init exited with status 0x0' от ядра. Режим --shell добавляет в initramfs dashell как /bin/sh и apis с симлинками cat, echo, env, ls, ps, poweroff и reboot, оставляя интерактивный шелл на serial-консоли. Режим --shell-test прогоняет тот же путь в CI: в serial подаются команды, проверяются вывод встроенной version шелла dashell, apis version, apis echo, apis env с переменной и запуском дочерней команды, cat /proc/version, строка ps с процессом aetheris, Tab-дополнение и перезапуск шелла после exit.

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

Ядро экспериментальное. Система однопользовательская, поэтому изоляции пользователей в ней нет и не планируется: недоверенный код в нём запускать нельзя. Защит от side-channel атак тоже нет. NVMe по умолчанию монтируется только на чтение, запись открывается параметром nvme.rw= с явным указанием раздела или серийника. Подробности в docs/ и kernel/src/nvme/policy.rs.

## Откуда ядро

Ядро Ferrite написано Aleksey Smolenchuk и живёт здесь: https://github.com/lxe/ferrite. Лицензия MIT, текст в LICENSE. Документация ядра сохранена в docs/.
