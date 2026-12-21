#!/usr/bin/env python3
"""Pack a directory as a gzipped newc-format cpio initramfs.
Usage: makecpio.py <root> <out.img>
Directories, regular files and symlinks are handled; /dev is left to devtmpfs.
"""
import gzip, io, os, stat, sys

root, out = sys.argv[1], sys.argv[2]
entries = []

for dirpath, dirnames, filenames in os.walk(root):
    dirnames.sort()
    filenames.sort()
    for name in dirnames + filenames:
        p = os.path.join(dirpath, name)
        rel = "./" + os.path.relpath(p, root)
        st = os.lstat(p)
        if stat.S_ISDIR(st.st_mode):
            entries.append((rel, 0o040755, b""))
        elif stat.S_ISLNK(st.st_mode):
            entries.append((rel, 0o120777, os.readlink(p).encode()))
        elif stat.S_ISREG(st.st_mode):
            entries.append((rel, 0o100755 if st.st_mode & 0o111 else 0o100644,
                            open(p, "rb").read()))
        # chr/blk/fifo/socket: skipped, devtmpfs provides /dev at boot

def pad(f, n=4):
    if f.tell() % n:
        f.write(b"\0" * (n - f.tell() % n))

buf = io.BytesIO()
for rel, fmode, data in entries:
    name = rel.encode()
    # newc: ino, mode, uid, gid, nlink, mtime, filesize, devmajor, devminor,
    # rdevmajor, rdevminor, namesize, check — exactly 13 fields
    fields = (0, fmode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(name) + 1, 0)
    buf.write(b"070701" + b"".join(b"%08X" % v for v in fields))
    buf.write(name)
    buf.write(b"\0")
    pad(buf)
    buf.write(data)
    pad(buf)

# trailer
trailer = b"TRAILER!!!"
fields = (0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, len(trailer) + 1, 0)
buf.write(b"070701" + b"".join(b"%08X" % v for v in fields))
buf.write(trailer)
buf.write(b"\0")
pad(buf)
buf.write(b"\0" * (512 - buf.tell() % 512) if buf.tell() % 512 else b"")

with open(out, "wb") as fh:
    fh.write(gzip.compress(buf.getvalue(), 9))
print(f"{out}: {os.path.getsize(out)} bytes gzipped, {len(entries)} entries, {buf.tell()} bytes raw")
