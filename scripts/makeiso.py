#!/usr/bin/env python3
"""ISO9660 level-1 image writer with an El Torito EFI boot catalog.
No external tools needed: OVMF/UEFI firmware reads plain ISO9660 with ';1'
name suffixes and boots through the EFI boot entry (no emulation).
Usage: makeiso.py <staging_dir> <efiboot_img> <out.iso> [volume_label]
staging_dir contains the tree to publish on the ISO; efiboot_img is a FAT
image holding \\EFI\\BOOT\\BOOTX64.EFI for strict El Torito-only firmware.
"""
import os, struct, sys, datetime

staging, efiboot, out = sys.argv[1], sys.argv[2], sys.argv[3]
label = (sys.argv[4] if len(sys.argv) > 4 else "SILEX")[:32]
SECTOR = 2048

# collect the tree: list of (iso_path, full_path) with dirs first
tree = []   # (rel_dir, name_iso, kind, size, src_path)
dirs = []
for dirpath, dirnames, filenames in os.walk(staging):
    dirnames.sort()
    for d in dirnames:
        rel = os.path.relpath(os.path.join(dirpath, d), staging)
        dirs.append(rel.replace(os.sep, "/"))
for dirpath, dirnames, filenames in os.walk(staging):
    dirnames.sort()
    filenames.sort()
    for f in filenames:
        full = os.path.join(dirpath, f)
        rel = os.path.relpath(full, staging).replace(os.sep, "/")
        parent = rel.rsplit("/", 1)[0] if "/" in rel else ""
        name = f.upper()
        if not (1 <= len(name) <= 30):
            raise SystemExit(f"iso name too long: {name}")
        tree.append((parent, name, "f", os.path.getsize(full), full))
for d in dirs:
    parent = d.rsplit("/", 1)[0] if "/" in d else ""
    name = d.rsplit("/", 1)[-1].upper()
    tree.append((parent, name, "d", 0, None))
tree.sort(key=lambda t: (t[0], t[1]))

sectors = []
def add_sector(data=b""):
    if len(data) > SECTOR:
        data = padded(data)
        first = len(sectors)
        for i in range(0, len(data), SECTOR):
            sectors.append(data[i:i + SECTOR])
        return first
    if len(data) < SECTOR:
        data = data + b"\0" * (SECTOR - len(data))
    sectors.append(data)
    return len(sectors) - 1

def padded(d):
    n = (len(d) + SECTOR - 1) // SECTOR * SECTOR
    return d + b"\0" * (n - len(d))

# reserve layout sectors
add_sector()  # s0..s15 system area
for _ in range(15):
    add_sector()
pvd_s = add_sector()          # 16
bootrec_s = add_sector()      # 17
vdst_s = add_sector()         # 18
# boot catalog + eltorito boot image
cat_s = add_sector()
efi_data = open(efiboot, "rb").read()
efi_s = add_sector(padded(efi_data))
# path tables (L then M)
lpt_s = add_sector()
mpt_s = add_sector()

def iso_dt(t=None):
    t = t or datetime.datetime.utcnow()
    return f"{t.year:04d}{t.month:02d}{t.day:02d}{t.hour:02d}{t.minute:02d}{t.second:02d}00".encode()

now = iso_dt()

def both32(v):
    return struct.pack("<I", v) + struct.pack(">I", v)

def both16(v):
    return struct.pack("<H", v) + struct.pack(">H", v)

def d7():
    t = datetime.datetime.utcnow()
    return bytes((max(0, t.year - 1900), t.month, t.day, t.hour, t.minute, t.second, 0))

def drec(name, lba, size, flags):
    n = name if isinstance(name, bytes) else name.encode()
    nl = len(n)
    rec_len = 33 + nl
    if rec_len % 2:
        rec_len += 1
    b = struct.pack("<BB", rec_len, 0)
    b += both32(lba) + both32(size)
    b += d7()
    b += struct.pack("<BBB", flags, 8, 0)
    b += both16(1)
    b += struct.pack("<B", nl) + n
    while len(b) % 2:
        b += b"\0"
    return b

def pte(name, lba, parent):
    n = name.encode()
    if n == b"\0":
        nl = 1
    else:
        nl = len(n)
    rl = 8 + nl
    if rl % 2:
        rl += 1
    b = struct.pack("<B", rl) + struct.pack("<B", 0) + struct.pack("<I", lba) + struct.pack("<H", parent) + n
    b += b"\0" * (rl - len(b))
    return b

# directory extents, first the root (needs lba before path tables are written)
root_dir_s = add_sector()
dir_s = {}
for d in dirs:
    dir_s[d] = add_sector()

def build_dir_extent(ident, lba_self, lba_parent):
    entries = b""
    if ident == "":
        entries += drec("\0", lba_self, 0, 2)
        entries += drec("\1", lba_parent, 0, 2)
        sub = [t for t in tree if t[0] == ""]
    else:
        entries += drec("\0", lba_self, 0, 2)
        entries += drec("\1", lba_parent, 0, 2)
        sub = [t for t in tree if t[0] == ident]
    for t in sub:
        _parent, name, kind, size, src = t
        if kind == "d":
            child = dir_s[(ident + "/" + name).strip("/") if ident else name]
            entries += drec(name, child, 0, 2)
        else:
            entries += drec(name, file_s[t[1] + "@" + ident], size, 0)
        while len(entries) % 2:
            entries += b"\0"
    return padded(entries)

# file extents
file_s = {}
for t in tree:
    if t[2] == "f":
        data = open(t[4], "rb").read()
        file_s[t[1] + "@" + t[0]] = add_sector(padded(data))

def build_dir(ident):
    lba_self = root_dir_s if ident == "" else dir_s[ident]
    par = "" if ident == "" else ident.rsplit("/", 1)[0]
    lba_par = root_dir_s if par == "" else dir_s[par]
    return build_dir_extent(ident, lba_self, lba_par)

root_ext = build_dir("")
for d in dirs:
    ext = build_dir(d)
    sectors[dir_s[d]] = ext
sectors[root_dir_s] = root_ext

# path tables
lpt = b""
mpt = b""
lpt += pte("\0", root_dir_s, 1)
mpt += pte("\0", root_dir_s, 1)
by_name = {d: i + 2 for i, d in enumerate(dirs)}
for d in dirs:
    par = d.rsplit("/", 1)[0] if "/" in d else ""
    num = by_name[par] if par else 1
    name = d.rsplit("/", 1)[-1].upper()
    lpt += pte(name, dir_s[d], num)
    mpt += pte(name, dir_s[d], num)
sectors[lpt_s] = padded(lpt)
sectors[mpt_s] = padded(mpt)

# file extents for the boot image and other files were allocated after dirs;
# make sure no allocation overlaps the dir sectors we just patched
def build_pvd():
    b = bytearray(SECTOR)
    b[0] = 1
    b[1:6] = b"CD001"
    b[6] = 1
    b[8:40] = b"SILEX OS".ljust(32)
    b[40:72] = label.ljust(32).encode()
    b[72:80] = b"\0" * 8
    b[80:84] = struct.pack("<I", len(sectors))
    b[84:88] = struct.pack(">I", len(sectors))
    b[88:90] = struct.pack("<H", 1); b[90:92] = struct.pack(">H", 1)
    b[92:94] = struct.pack("<H", 1); b[94:96] = struct.pack(">H", 1)
    b[96:98] = struct.pack("<H", SECTOR); b[98:100] = struct.pack(">H", SECTOR)
    b[100:104] = struct.pack("<I", len(lpt)); b[104:108] = struct.pack(">I", len(lpt))
    b[108:112] = struct.pack("<I", lpt_s)
    b[112:116] = struct.pack("<I", 0)
    b[116:120] = struct.pack(">I", mpt_s)
    b[120:124] = struct.pack(">I", 0)
    b[156:190] = drec("\0", root_dir_s, 0, 2)
    b[190:318] = b"SILEX".ljust(128)
    b[318:446] = b"SILEX".ljust(128)
    b[446:574] = b"SILEX BUILD".ljust(128)
    b[574:702] = b"SILEX".ljust(128)
    b[702:739] = b"".ljust(37)
    b[739:776] = b"".ljust(37)
    b[776:813] = b"".ljust(37)
    for i, off in enumerate((813, 830, 847, 864)):
        b[off:off + 17] = now[:17].ljust(17, b"\0")
    b[881] = 1
    b[882] = 0
    b[883:1395] = b"\0" * 512
    b[1395:2048] = b"\0" * 653
    return bytes(b)

def build_bootrec():
    b = b"\0CD001" + b"\1"
    b += b"EL TORITO SPECIFICATION".ljust(32, b"\0")
    b += b"\0" * 32
    b += struct.pack("<I", cat_s)
    b += b"\0" * 1973
    assert len(b) == SECTOR
    return b

def build_catalog():
    v = struct.pack("<BB", 1, 0xEF)
    v += b"\0" * 2
    v += b"ISO9660IMG ".ljust(24)
    v += struct.pack("<H", 0) + b"\x55\xAA"
    assert len(v) == 32, len(v)
    words = struct.unpack("<16H", v)
    cksum = (0 - sum(words)) & 0xFFFF
    v = v[:28] + struct.pack("<H", cksum) + v[30:]
    n512 = (len(efi_data) + 511) // 512
    e = struct.pack("<BB", 0x88, 0x00)
    e += struct.pack("<H", 0x0000)
    e += struct.pack("<B", 0xEF)
    e += struct.pack("<B", 0x00)
    e += struct.pack("<H", n512)
    e += struct.pack("<I", efi_s)
    e += b"\0" * 20
    assert len(e) == 32, len(e)
    return padded(v + e)

sectors[pvd_s] = build_pvd()
sectors[bootrec_s] = build_bootrec()
sectors[vdst_s] = b"\xFFCD001\1" + b"\0" * 2041
sectors[cat_s] = build_catalog()

print(f"lpt_s={lpt_s} mpt_s={mpt_s} root_dir_s={root_dir_s} dir_s={dir_s} file_s={ {k: v for k, v in list(file_s.items())[:3]} } len(lpt)={len(lpt)}")
for i, sec in enumerate(sectors):
    if len(sec) != SECTOR:
        print(f"BAD sector {i}: {len(sec)} bytes")
with open(out, "wb") as fh:
    for sec in sectors:
        fh.write(sec)
print(f"{out}: {os.path.getsize(out)} bytes, {len(sectors)} sectors, {len([t for t in tree if t[2]=='f'])} files, {len(dirs)} subdirs")
