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

Обе сборки проверяются в CI при каждом пуше.

## Запуск

Скрипты апстрима поднимают ядро в QEMU с готовым initramfs. ./scripts/compare.sh гоняет дифференциальный набор тестов против Linux, ./scripts/ferrite-vm.sh грузит гостя без диска. Полный список с флагами - в docs/TESTING.md.

## Статус

Ядро экспериментальное. Защит от side-channel атак нет, изоляции пользователей нет, поэтому недоверенный код в нём запускать нельзя. NVMe по умолчанию монтируется только на чтение, запись открывается параметром nvme.rw= с явным указанием раздела или серийника. Подробности в docs/ и kernel/src/nvme/policy.rs.

## Откуда ядро

Ядро Ferrite написано Aleksey Smolenchuk и живёт здесь: https://github.com/lxe/ferrite. Лицензия MIT, текст в LICENSE. Документация ядра сохранена в docs/.
