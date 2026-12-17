import os
import sys


def pad(n):
    return b"\0" * ((4 - n % 4) % 4)


def entry(name, mode, data, ino):
    namesize = len(name) + 1
    header = "070701" + "".join(
        "%08X" % v
        for v in (
            ino,
            mode,
            0,
            0,
            1,
            0,
            len(data),
            0,
            0,
            0,
            0,
            namesize,
            0,
        )
    )
    blob = header.encode("ascii") + name + b"\0" + pad(110 + namesize) + data + pad(len(data))
    return blob


def main():
    out = sys.stdout.buffer
    ino = 0
    for line in sys.stdin:
        path = line.rstrip("\n")
        st = os.lstat(path)
        ino += 1
        if os.path.islink(path):
            target = os.readlink(path).encode()
            out.write(entry(path.encode(), st.st_mode & 0o7777 | 0o120000, target, ino))
        elif os.path.isdir(path):
            out.write(entry(path.encode(), st.st_mode & 0o7777 | 0o040000, b"", ino))
        else:
            with open(path, "rb") as f:
                out.write(entry(path.encode(), st.st_mode & 0o7777 | 0o100000, f.read(), ino))
    ino += 1
    out.write(entry(b"TRAILER!!!", 0, b"", ino))
    out.write(b"\0" * ((512 - out.tell() % 512) % 512))


main()
