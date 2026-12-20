#!/usr/bin/env python3
# Generate docs/SYSCALLS.md from the code: kurogane's nr constants, the
# wrapper functions that use them, and the kernel's dispatch table.
# The doc is regenerated; never hand-edit the generated tables.
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
KUROGANE = ROOT / "userland/kurogane/src"
KERNEL = ROOT / "kernel/src/syscall"
DOC = ROOT / "docs/SYSCALLS.md"

RU_NAMES = {
    "READ": "чтение", "WRITE": "запись", "OPEN": "открытие", "CLOSE": "закрытие",
    "STAT": "метаданные по пути", "FSTAT": "метаданные fd", "LSTAT": "метаданные без разыменования",
    "POLL": "ожидание событий fd", "IOCTL": "терминальные ioctl", "RT_SIGACTION": "обработчик сигнала",
    "RT_SIGPROCMASK": "маска сигналов", "NANOSLEEP": "сон", "CLOCK_GETTIME": "время",
    "GETPID": "pid", "PIPE": "канал", "DUP2": "копия fd", "FORK": "форк", "EXECVE": "exec",
    "EXIT": "выход процесса", "WAIT4": "ожидание ребёнка", "KILL": "сигнал процессу",
    "SOCKET": "сокет", "CONNECT": "подключение", "ACCEPT": "приём подключения",
    "SENDTO": "отправка датаграммы", "RECVFROM": "приём датаграммы", "SENDMSG": "sendmsg",
    "RECVMSG": "recvmsg", "SHUTDOWN": "полузакрытие", "BIND": "привязка адреса",
    "LISTEN": "очередь слушателя", "GETSOCKNAME": "локальный адрес", "GETPEERNAME": "адрес пира",
    "SOCKETPAIR": "пара связанных сокетов", "SETSOCKOPT": "опция сокета", "GETSOCKOPT": "чтение опции",
    "ACCEPT4": "accept4", "CHDIR": "смена каталога", "GETCWD": "текущий каталог",
    "SETPGID": "группа процессов", "SETSID": "новая сессия", "MKDIR": "каталог",
    "GETPPID": "pid родителя", "PIVOT_ROOT": "смена корня", "CHROOT": "корень",
    "MOUNT": "монтирование", "UMOUNT2": "отмонтирование", "GETDENTS64": "чтение каталога",
    "RENAME": "переименование", "UNLINKAT": "удаление (at)", "UNLINK": "удаление",
    "LINK": "жёсткая ссылка", "SYMLINK": "символическая ссылка", "READLINK": "чтение ссылки",
    "CHMOD": "права", "STATFS": "статистика ФС", "UNAME": "имя системы", "SYSLOG": "кольцо лога ядра",
    "SYNC": "сброс кеша ФС", "UTIMES": "времена файла", "REBOOT": "reboot/poweroff",
    "SETHOSTNAME": "имя хоста", "EXIT_GROUP": "выход группы потоков",
}


def parse_nr():
    src = (KUROGANE / "sys.rs").read_text()
    block = re.search(r"pub mod nr \{(.*?)\n\}", src, re.S).group(1)
    return [(m.group(1), int(m.group(2)))
            for m in re.finditer(r"pub const (\w+): usize = (\d+);", block)]


def parse_wrappers(nr_names):
    # map nr::CONST -> ["module::fn", ...]
    out = {n: [] for n, _ in nr_names}
    for path in sorted(KUROGANE.glob("*.rs")):
        mod = path.stem
        text = path.read_text()
        for m in re.finditer(r"((?:pub )?fn (\w+)\s*\()", text):
            start = m.start()
            fn_name = m.group(2)
            # find function body extent by brace matching
            i = text.find("{", m.end() - 1)
            depth, j = 0, i
            while j < len(text):
                if text[j] == "{":
                    depth += 1
                elif text[j] == "}":
                    depth -= 1
                    if depth == 0:
                        break
                j += 1
            body = text[start:j]
            for cn in set(re.findall(r"nr::([A-Z0-9_]+)", body)):
                if cn in out and mod != "sys":
                    entry = fn_name if mod == "lib" else f"{mod}::{fn_name}"
                    if entry not in out[cn]:
                        out[cn].append(entry)
    return out


def parse_kernel_dispatch():
    src = (KERNEL / "mod.rs").read_text()
    handled = {}
    for m in re.finditer(r"^\s*([0-9][0-9\.=| ]*?)\s*=>\s*([A-Za-z_0-9:]+|\{)", src, re.M):
        handler = m.group(2)
        if handler in ("Some", "Ok"):
            handler = "(fast-path)"
        elif handler == "{":
            handler = "(inline)"
        for part in m.group(1).split("|"):
            part = part.strip()
            if not part:
                continue
            if "..=" in part:
                lo, hi = (int(x) for x in part.split("..="))
            else:
                lo = hi = int(part)
            for n in range(lo, hi + 1):
                handled.setdefault(n, set()).add(handler)
    return handled


def main():
    nr = parse_nr()
    wrappers = parse_wrappers(nr)
    handled = parse_kernel_dispatch()

    problems = []
    for name, num in nr:
        if num not in handled:
            problems.append(f"nr::{name}={num}: no kernel dispatch entry")
    if problems:
        print("SYSCALL DOC CHECK FAILED:")
        for p in problems:
            print(" ", p)
        sys.exit(1)

    by_num = {}
    for name, num in nr:
        by_num.setdefault(num, []).append(name)

    lines = []
    lines.append("# Системные вызовы kurogane\n")
    lines.append("Таблица обёрток kurogane с номерами Linux ABI (x86_64) и обработчиками ядра. ")
    lines.append("Источник истины — код: `nr`-константы в `userland/kurogane/src/sys.rs`, вызовы в модулях, ")
    lines.append("dispatch в `kernel/src/syscall/mod.rs`. Документ регенерируется скриптом ")
    lines.append("`scripts/gen-syscalls-doc.py`, руками таблицу не править.\n")
    lines.append("Слой: пользовательские модули (`fs`, `io`, `net`, `process`, `signal`, `stat`, `time`, `termios`) ")
    lines.append("вызывают `syscall0..6` из `sys.rs` с номерами из `nr`; ядро матчит номер в dispatch и отвечает Errno.\n")
    lines.append("| № | вызов | kurogane `nr` | обёртки (модуль::fn) | обработчик ядра |")
    lines.append("| --: | --- | --- | --- | --- |")
    def clean(h: str) -> str:
        return h.removeprefix("crate::").removeprefix("sys_")

    for num in sorted(by_num):
        names = ", ".join(by_num[num])
        wr = ", ".join(wrappers.get(by_num[num][0], [])) or "—"
        hs = ", ".join(clean(h) for h in sorted(handled[num])) or "—"
        lines.append(f"| {num} | {RU_NAMES.get(by_num[num][0], '')} | {names} | {wr} | {hs} |")
    lines.append("")

    extra = sorted(n for n in handled if n not in by_num)
    if extra:
        lines.append("Обработаны ядром, но в kurogane обёртки нет — путь для чужих glibc/musl-бинарников ")
        lines.append("и будущих модулей:\n")
        lines.append("| № | обработчик ядра |")
        lines.append("| --: | --- |")
        for n in extra:
            hs = ", ".join(clean(h) for h in sorted(handled[n]))
            lines.append(f"| {n} | {hs} |")
        lines.append("")

    unwrapped = [(n, num) for n, num in nr if not wrappers[n]]
    DOC.write_text("\n".join(lines))
    total_wrapped = len(nr) - len(unwrapped)
    unused_txt = ", ".join(f"{n}={num}" for n, num in unwrapped) or "нет"
    print(f"SYSCALLS DOC OK: {len(nr)} wrapped ({total_wrapped} used, {len(unwrapped)} unused [{unused_txt}]), "
          f"{len(handled)} kernel numbers, {len(extra)} kernel-only")
    subprocess.run(["git", "diff", "--stat", "docs/SYSCALLS.md"], cwd=ROOT,
                   capture_output=True)


if __name__ == "__main__":
    main()
