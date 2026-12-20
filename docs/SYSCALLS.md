# Системные вызовы kurogane

Таблица обёрток kurogane с номерами Linux ABI (x86_64) и обработчиками ядра. 
Источник истины — код: `nr`-константы в `userland/kurogane/src/sys.rs`, вызовы в модулях, 
dispatch в `kernel/src/syscall/mod.rs`. Документ регенерируется скриптом 
`scripts/gen-syscalls-doc.py`, руками таблицу не править.

Слой: пользовательские модули (`fs`, `io`, `net`, `process`, `signal`, `stat`, `time`, `termios`) 
вызывают `syscall0..6` из `sys.rs` с номерами из `nr`; ядро матчит номер в dispatch и отвечает Errno.

| № | вызов | kurogane `nr` | обёртки (модуль::fn) | обработчик ядра |
| --: | --- | --- | --- | --- |
| 0 | чтение | READ | io::read | read |
| 1 | запись | WRITE | io::write | write |
| 2 | открытие | OPEN | io::open | openat |
| 3 | закрытие | CLOSE | io::close | close |
| 4 | метаданные по пути | STAT | stat::stat | fstatat |
| 5 | метаданные fd | FSTAT | stat::fstat | fstat |
| 6 | метаданные без разыменования | LSTAT | stat::lstat | fstatat |
| 7 | ожидание событий fd | POLL | net::poll | poll |
| 13 | обработчик сигнала | RT_SIGACTION | signal::sigaction | rt_sigaction |
| 14 | маска сигналов | RT_SIGPROCMASK | signal::sigprocmask | rt_sigprocmask |
| 16 | терминальные ioctl | IOCTL | termios::ioctl | ioctl |
| 22 | канал | PIPE | io::pipe | pipe2 |
| 33 | копия fd | DUP2 | io::dup2 | dup3 |
| 35 | сон | NANOSLEEP | time::nanosleep | nanosleep |
| 39 | pid | GETPID | process::getpid | (fast-path) |
| 41 | сокет | SOCKET | net::socket | net::dispatch |
| 42 | подключение | CONNECT | net::connect | net::dispatch |
| 43 | приём подключения | ACCEPT | net::accept | net::dispatch |
| 44 | отправка датаграммы | SENDTO | net::send, net::sendto | net::dispatch |
| 45 | приём датаграммы | RECVFROM | net::recv, net::recvfrom | net::dispatch |
| 46 | sendmsg | SENDMSG | net::sendmsg | net::dispatch |
| 47 | recvmsg | RECVMSG | net::recvmsg | net::dispatch |
| 48 | полузакрытие | SHUTDOWN | net::shutdown | net::dispatch |
| 49 | привязка адреса | BIND | net::bind | net::dispatch |
| 50 | очередь слушателя | LISTEN | net::listen | net::dispatch |
| 51 | локальный адрес | GETSOCKNAME | net::getsockname | net::dispatch |
| 52 | адрес пира | GETPEERNAME | net::getpeername | net::dispatch |
| 53 | пара связанных сокетов | SOCKETPAIR | net::socketpair | net::dispatch |
| 54 | опция сокета | SETSOCKOPT | net::setsockopt | net::dispatch |
| 55 | чтение опции | GETSOCKOPT | net::getsockopt | net::dispatch |
| 57 | форк | FORK | process::fork | clone |
| 59 | exec | EXECVE | process::execve | execve |
| 60 | выход процесса | EXIT | — | task::process::exit_thread_with_frame |
| 61 | ожидание ребёнка | WAIT4 | process::wait4 | wait4 |
| 62 | сигнал процессу | KILL | process::kill, signal::kill | task::signal::kill |
| 63 | имя системы | UNAME | process::uname | uname |
| 79 | текущий каталог | GETCWD | fs::getcwd | getcwd |
| 80 | смена каталога | CHDIR | fs::chdir | chdir |
| 82 | переименование | RENAME | fs::rename | renameat2 |
| 83 | каталог | MKDIR | fs::mkdir | mkdirat |
| 84 | удаление (at) | UNLINKAT | fs::rmdir | unlinkat |
| 86 | жёсткая ссылка | LINK | fs::link | linkat |
| 87 | удаление | UNLINK | fs::unlink | unlinkat |
| 88 | символическая ссылка | SYMLINK | fs::symlink | symlinkat |
| 89 | чтение ссылки | READLINK | fs::readlink | readlinkat |
| 90 | права | CHMOD | fs::chmod | fchmodat |
| 103 | кольцо лога ядра | SYSLOG | klog::syslog | syslog |
| 109 | группа процессов | SETPGID | process::setpgid | task::process::setpgid |
| 110 | pid родителя | GETPPID | process::getppid | (fast-path) |
| 112 | новая сессия | SETSID | process::setsid | task::process::setsid |
| 137 | статистика ФС | STATFS | fs::statfs | statfs |
| 155 | смена корня | PIVOT_ROOT | fs::pivot_root | pivot_root |
| 161 | корень | CHROOT | fs::chroot | chroot |
| 162 | сброс кеша ФС | SYNC | fs::sync | (inline) |
| 165 | монтирование | MOUNT | fs::mount | mount |
| 166 | отмонтирование | UMOUNT2 | fs::umount2 | umount |
| 169 | reboot/poweroff | REBOOT | process::reboot | reboot |
| 170 | имя хоста | SETHOSTNAME | process::sethostname | sethostname |
| 217 | чтение каталога | GETDENTS64 | io::getdents64 | getdents |
| 228 | время | CLOCK_GETTIME | time::clock_gettime | clock_gettime |
| 231 | выход группы потоков | EXIT_GROUP | process::exit | task::process::exit_group_with_frame |
| 235 | времена файла | UTIMES | stat::utimes_now | utimes |
| 288 | accept4 | ACCEPT4 | net::accept4 | net::dispatch |

Обработаны ядром, но в kurogane обёртки нет — путь для чужих glibc/musl-бинарников 
и будущих модулей:

| № | обработчик ядра |
| --: | --- |
| 8 | lseek |
| 9 | mmap |
| 10 | mprotect |
| 11 | munmap |
| 12 | brk |
| 15 | task::signal::sigreturn |
| 17 | pread |
| 18 | pwrite |
| 19 | readv |
| 20 | writev |
| 21 | faccessat |
| 23 | select |
| 24 | (inline) |
| 25 | mremap |
| 26 | msync |
| 27 | mincore |
| 28 | madvise |
| 32 | dup |
| 34 | pause |
| 36 | getitimer |
| 37 | alarm |
| 38 | setitimer |
| 40 | sendfile |
| 56 | clone |
| 58 | clone |
| 72 | fcntl |
| 73 | flock |
| 74 | (inline) |
| 75 | (inline) |
| 76 | truncate |
| 77 | ftruncate |
| 78 | getdents |
| 81 | fchdir |
| 85 | openat |
| 91 | fchmod |
| 92 | fchownat |
| 93 | fchown |
| 94 | fchownat |
| 95 | umask |
| 96 | gettimeofday |
| 97 | prlimit |
| 98 | getrusage |
| 99 | sysinfo |
| 100 | times |
| 101 | task::ptrace::sys_ptrace |
| 102 | (fast-path) |
| 104 | (fast-path) |
| 105 | setresuid |
| 106 | setresgid |
| 107 | (fast-path) |
| 108 | (fast-path) |
| 111 | (fast-path) |
| 113 | setresuid |
| 114 | setresgid |
| 115 | getgroups |
| 116 | setgroups |
| 117 | setresuid |
| 118 | getresuid |
| 119 | setresgid |
| 120 | getresgid |
| 121 | getpgid |
| 122 | (fast-path) |
| 123 | (fast-path) |
| 124 | getsid |
| 125 | capget |
| 126 | capset |
| 127 | rt_sigpending |
| 128 | rt_sigtimedwait |
| 129 | rt_sigqueueinfo |
| 130 | rt_sigsuspend |
| 131 | sigaltstack |
| 132 | utime |
| 133 | mknodat |
| 135 | (fast-path) |
| 138 | fstatfs |
| 140 | getpriority |
| 141 | setpriority |
| 142 | sched_misc |
| 143 | sched_misc |
| 144 | sched_misc |
| 145 | sched_misc |
| 146 | sched_misc |
| 147 | sched_misc |
| 148 | sched_misc |
| 149 | (fast-path) |
| 150 | (fast-path) |
| 151 | (fast-path) |
| 152 | (fast-path) |
| 157 | prctl |
| 158 | arch_prctl |
| 160 | prlimit |
| 164 | settimeofday |
| 171 | setdomainname |
| 186 | (fast-path) |
| 200 | tgkill |
| 201 | time |
| 202 | futex |
| 203 | sched_setaffinity |
| 204 | sched_getaffinity |
| 213 | epoll_create1 |
| 218 | (inline) |
| 219 | Err |
| 221 | (fast-path) |
| 222 | timer |
| 223 | timer |
| 224 | timer |
| 225 | timer |
| 226 | timer |
| 227 | clock_settime |
| 229 | clock_getres |
| 230 | clock_nanosleep |
| 232 | epoll_pwait |
| 233 | epoll_ctl |
| 234 | tgkill |
| 247 | waitid |
| 253 | fs::inotify::sys_inotify_init1 |
| 254 | fs::inotify::sys_inotify_add_watch |
| 255 | fs::inotify::sys_inotify_rm_watch |
| 257 | openat |
| 258 | mkdirat |
| 259 | mknodat |
| 260 | fchownat |
| 261 | utimes |
| 262 | fstatat |
| 263 | unlinkat |
| 264 | renameat2 |
| 265 | linkat |
| 266 | symlinkat |
| 267 | readlinkat |
| 268 | fchmodat |
| 269 | faccessat |
| 270 | pselect6 |
| 271 | ppoll |
| 272 | task::process::unshare |
| 273 | (inline) |
| 274 | get_robust_list |
| 275 | Err |
| 276 | Err |
| 277 | (fast-path) |
| 278 | Err |
| 280 | utimensat |
| 281 | epoll_pwait |
| 282 | signalfd4 |
| 283 | timerfd_create |
| 284 | eventfd2 |
| 285 | fallocate |
| 286 | timerfd_settime |
| 287 | timerfd_gettime |
| 289 | signalfd4 |
| 290 | eventfd2 |
| 291 | epoll_create1 |
| 292 | dup3 |
| 293 | pipe2 |
| 294 | fs::inotify::sys_inotify_init1 |
| 295 | readv |
| 296 | writev |
| 297 | rt_sigqueueinfo |
| 299 | net::dispatch |
| 302 | prlimit |
| 307 | net::dispatch |
| 309 | getcpu |
| 310 | task::ptrace::sys_process_vm_rw |
| 311 | task::ptrace::sys_process_vm_rw |
| 316 | renameat2 |
| 317 | seccomp::sys_seccomp |
| 318 | getrandom |
| 319 | memfd_create |
| 320 | kexec::sys_kexec_file_load |
| 322 | execve |
| 324 | membarrier |
| 326 | copy_file_range |
| 327 | (inline) |
| 328 | (inline) |
| 332 | statx |
| 334 | Err |
| 424 | pidfd_send_signal |
| 434 | pidfd_open |
| 435 | clone3 |
| 436 | close_range |
| 437 | openat2 |
| 439 | faccessat |
| 441 | epoll_pwait2 |
| 442 | mount_setattr |
| 452 | fchmodat2 |
