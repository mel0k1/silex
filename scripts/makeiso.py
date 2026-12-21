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
esp_img = sys.argv[5] if len(sys.argv) > 5 else None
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
        # strict ISO9660 level 1: version suffix required by picky parsers
        tree.append((parent, name + ";1", "f", os.path.getsize(full), full))
for d in dirs:
    parent = d.rsplit("/", 1)[0] if "/" in d else ""
    name = d.rsplit("/", 1)[-1].upper() + ";1"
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

def pte(name, lba, parent, be=False):
    n = name.encode()
    nl = 1 if n == b"\0" else len(n)
    rl = 8 + nl
    if rl % 2:
        rl += 1
    lba_bytes = struct.pack(">I", lba) if be else struct.pack("<I", lba)
    parent_bytes = struct.pack(">H", parent) if be else struct.pack("<H", parent)
    # ISO9660 path table record: first byte is the NAME length, not the
    # record length (that is the directory record convention)
    b = struct.pack("<B", nl) + struct.pack("<B", 0) + lba_bytes + parent_bytes + n
    b += b"\0" * (rl - len(b))
    return b

# directory extents, first the root (needs lba before path tables are written)
root_dir_s = add_sector()
dir_s = {}
for d in dirs:
    dir_s[d] = add_sector()

def build_dir_extent(ident, lba_self, lba_parent):
    entries = b""
    # directory extents are always one 2048-byte sector here; the dir record
    # "size" field must carry that size (pycdlib/Rufus read children up to it)
    if ident == "":
        entries += drec("\0", lba_self, 2048, 2)
        entries += drec("\1", lba_parent, 2048, 2)
        sub = [t for t in tree if t[0] == ""]
    else:
        entries += drec("\0", lba_self, 2048, 2)
        entries += drec("\1", lba_parent, 2048, 2)
        sub = [t for t in tree if t[0] == ident]
    for t in sub:
        _parent, name, kind, size, src = t
        if kind == "d":
            child = dir_s[(ident + "/" + name.rsplit(";1", 1)[0]).strip("/") if ident else name.rsplit(";1", 1)[0]]
            entries += drec(name, child, 2048, 2)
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
mpt += pte("\0", root_dir_s, 1, be=True)
by_name = {d: i + 2 for i, d in enumerate(dirs)}
for d in dirs:
    par = d.rsplit("/", 1)[0] if "/" in d else ""
    num = by_name[par] if par else 1
    name = d.rsplit("/", 1)[-1].upper()
    lpt += pte(name, dir_s[d], num)
    mpt += pte(name, dir_s[d], num, be=True)
sectors[lpt_s] = padded(lpt)
sectors[mpt_s] = padded(mpt)

# file extents for the boot image and other files were allocated after dirs;
# make sure no allocation overlaps the dir sectors we just patched
def build_pvd():
    # ECMA-119 PVD with exact standard field offsets (Rufus/pycdlib parse
    # these strictly; earlier revisions had fields shifted by 32 bytes).
    b = bytearray(SECTOR)
    b[0] = 1
    b[1:6] = b"CD001"
    b[6] = 1
    b[7] = 0
    b[8:40] = b"SILEX OS".ljust(32)
    b[40:72] = label.ljust(32).encode()
    b[72:80] = b"\0" * 8
    b[80:84] = struct.pack("<I", len(sectors))
    b[84:88] = struct.pack(">I", len(sectors))
    b[88:120] = b"\0" * 32
    b[120:122] = struct.pack("<H", 1); b[122:124] = struct.pack(">H", 1)
    b[124:126] = struct.pack("<H", 1); b[126:128] = struct.pack(">H", 1)
    b[128:130] = struct.pack("<H", SECTOR); b[130:132] = struct.pack(">H", SECTOR)
    b[132:136] = struct.pack("<I", len(lpt)); b[136:140] = struct.pack(">I", len(lpt))
    b[140:144] = struct.pack("<I", lpt_s)
    b[144:148] = struct.pack("<I", 0)
    b[148:152] = struct.pack(">I", mpt_s)
    b[152:156] = struct.pack(">I", 0)
    b[156:190] = drec("\0", root_dir_s, 2048, 2)
    b[190:318] = b"SILEX".ljust(128)
    b[318:446] = b"SILEX".ljust(128)
    b[446:574] = b"SILEX BUILD".ljust(128)
    b[574:702] = b"SILEX".ljust(128)
    b[702:739] = b"".ljust(37)
    b[739:776] = b"".ljust(37)
    b[776:813] = b"".ljust(37)
    for off in (813, 830, 847, 864):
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
import struct as _st, zlib

iso_bytes = b"".join(sectors)
iso_sectors = len(sectors)

payload = bytearray(iso_bytes)

if esp_img is not None:
    # Wrap the ISO in a GPT so the very same file works as a bootable USB
    # image (Rufus / dd): firmware sees the EFI System Partition and boots
    # \\EFI\\BOOT\\BOOTX64.EFI straight from its FAT. A protective MBR keeps
    # legacy parsers happy. The ISO9660 volume itself is unchanged, so CD
    # booting through the El Torito catalog still works.
    # NOTE: GPT LBAs are counted in 512-byte sectors, not in 2048-byte CD
    # sectors; all the numbers below are 512-byte LBA units.
    esp = bytearray(open(esp_img, "rb").read())
    if len(esp) % SECTOR:
        esp += b"\0" * (SECTOR - len(esp) % SECTOR)
    LBA = 512
    part_start = ((len(iso_bytes) + 1048575) // 1048576) * 1048576  # 1 MiB aligned offset
    LBA = 512
    part_lbas = len(esp) // LBA
    disk_guid = bytes.fromhex("9b3c1e5a2d7f4b68a1c05d94e2f30617")
    part_guid = bytes.fromhex("4b7e1d92c6a35841903bf2d7e6a8c514")
    ESP_TYPE = bytes.fromhex("28732ac11ff8d211ba4b00a0c93ec93b")  # C12A7328-...

    payload = bytearray(iso_bytes)
    print(f"    dbg: iso_bytes={len(iso_bytes)} part_start={part_start}")
    payload += b"\0" * (part_start - len(payload))
    print(f"    dbg: after pad len={len(payload)}")
    payload += esp
    print(f"    dbg: after esp len={len(payload)} esp_head={bytes(esp[:8]).hex()} payload@ps={bytes(payload[part_start:part_start+8]).hex()}")
    # backup GPT sits right after the ESP: 8 LBAs of entries + 1 header LBA
    backup_entries_off = part_start + len(esp)
    backup_header_off = backup_entries_off + 32 * LBA  # 128 entries x 128 B = 16 KiB
    total = (backup_header_off + LBA) // LBA  # total device size in 512B LBAs
    backup_entries_lba = backup_entries_off // LBA
    backup_header_lba = backup_header_off // LBA

    # protective MBR (first 512 bytes of the file)
    mbr = bytearray(LBA)
    mbr[446 + 4] = 0xEE  # GPT protective; UEFI boots via the GPT, not this
    _st.pack_into("<I", mbr, 446 + 8, 1)
    _st.pack_into("<I", mbr, 446 + 12, min(total - 1, 0xFFFFFFFF))
    mbr[510:512] = b"\x55\xAA"
    payload[0:LBA] = mbr
    print(f"    dbg2 after mbr: payload@ps={bytes(payload[part_start:part_start+4]).hex()}")

    def entry(type_guid, unique_guid, first, last):
        e = bytearray(128)
        e[0:16] = type_guid
        e[16:32] = unique_guid
        _st.pack_into("<Q", e, 32, first)
        _st.pack_into("<Q", e, 40, last)
        name16 = "ESP".encode("utf-16-le")
        e[56:56 + len(name16)] = name16
        return bytes(e)

    def gpt_header(my, alt, entries_lba):
        h = bytearray(92)
        h[0:8] = b"EFI PART"
        _st.pack_into("<I", h, 8, 0x00010000)  # revision 1.0
        _st.pack_into("<I", h, 12, 92)
        _st.pack_into("<Q", h, 24, my)
        _st.pack_into("<Q", h, 32, alt)
        _st.pack_into("<Q", h, 40, 34)          # first usable
        _st.pack_into("<Q", h, 48, total - 34)  # last usable
        h[56:72] = disk_guid
        _st.pack_into("<Q", h, 72, entries_lba)
        _st.pack_into("<I", h, 80, 128)
        _st.pack_into("<I", h, 84, 128)
        return h

    ents = bytearray(128 * 128)
    ents[0:128] = entry(ESP_TYPE, part_guid, part_start // LBA,
                        part_start // LBA + part_lbas - 1)
    ents_crc = zlib.crc32(ents) & 0xFFFFFFFF

    h = bytearray(gpt_header(1, backup_header_lba, 2))
    _st.pack_into("<I", h, 16, 0)
    _st.pack_into("<I", h, 88, ents_crc)
    _st.pack_into("<I", h, 16, zlib.crc32(h) & 0xFFFFFFFF)
    h += b"\0" * (LBA - len(h))  # slice assignment must keep length fixed
    payload[LBA:2 * LBA] = h
    print(f"    dbg2 after hdr: payload@ps={bytes(payload[part_start:part_start+4]).hex()}")
    payload[2 * LBA:2 * LBA + 16384] = ents  # primary entries: ISO system area, unused
    print(f"    dbg2 after ents: payload@ps={bytes(payload[part_start:part_start+4]).hex()} len={len(payload)}")

    bh = bytearray(gpt_header(backup_header_lba, 1, backup_entries_lba))
    _st.pack_into("<I", bh, 16, 0)
    _st.pack_into("<I", bh, 88, ents_crc)
    _st.pack_into("<I", bh, 16, zlib.crc32(bh) & 0xFFFFFFFF)
    payload += b"\0" * (backup_entries_off - len(payload))
    payload += ents
    print(f"    dbg2 after backup ents: payload@ps={bytes(payload[part_start:part_start+4]).hex()} len={len(payload)}")
    payload += b"\0" * (backup_header_off - len(payload))
    payload += bh
    if payload[part_start:part_start + 8] != esp[:8]:
        raise SystemExit("BUG: ESP data missing at part_start")
    print(f"    esp data verified at {part_start}, total {len(payload)} bytes")
    if len(payload) % LBA:
        payload += b"\0" * (LBA - len(payload) % LBA)

with open(out, "wb") as fh:
    fh.write(payload)
# self-check: read the file back and make sure the ESP landed
chk = open(out, "rb").read()
if esp_img is not None and chk[part_start:part_start + 8] != esp[:8]:
    raise SystemExit(f"BUG: file on disk lost ESP data at {part_start}")
print(f"    file self-check OK: {len(chk)} bytes")
print(f"{out}: {len(payload)} bytes ({len(payload)//1048576} MiB), {len(sectors)} iso sectors, {len([t for t in tree if t[2]=='f'])} files, {len(dirs)} subdirs, esp={'yes' if esp_img else 'no'}")
