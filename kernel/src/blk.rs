
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::any::Any;
use crate::errno::*;
use crate::fs::{self, dev::mkdev, File, Inode, IoBuf, IoSrc, Stat, S_IFBLK};
use crate::mm::{p2v, uaccess};
use crate::sync::SpinLock;

const BLKGETSIZE: u32 = 0x1260;
const BLKSSZGET: u32 = 0x1268;
const BLKBSZGET: u32 = 0x8008_1270;
const BLKGETSIZE64: u32 = 0x8008_1272;

pub trait BlockDevice: Send + Sync {
    fn name(&self) -> &str;
    fn block_size(&self) -> u32;
    fn num_blocks(&self) -> u64;
    fn read_blocks(&self, lba: u64, buf: &mut [u8]) -> KResult<()>;
    fn write_blocks(&self, lba: u64, buf: &[u8]) -> KResult<()>;
    
    fn write_blocks_fua(&self, lba: u64, buf: &[u8]) -> KResult<()> {
        self.write_blocks(lba, buf)?;
        self.flush()
    }
    
    
    fn read_pages_dma(&self, lba: u64, pfns: &[usize]) -> KResult<()> {
        if pfns.is_empty() { return Ok(()); }
        let bs = self.block_size() as u64;
        if bs == 0 || 4096 % bs != 0 { return Err(EINVAL); }
        let spb = 4096 / bs;
        for (i, &pfn) in pfns.iter().enumerate() {
            let dst = unsafe { core::slice::from_raw_parts_mut(p2v((pfn as u64) << 12) as *mut u8, 4096) };
            self.read_blocks(lba + (i as u64) * spb, dst)?;
        }
        Ok(())
    }
    
    fn write_phys_dma(&self, lba: u64, phys: u64, len: usize, fua: bool) -> KResult<()> {
        let src = unsafe { core::slice::from_raw_parts(p2v(phys) as *const u8, len) };
        if fua { self.write_blocks_fua(lba, src) } else { self.write_blocks(lba, src) }
    }
    
    fn write_phys_batch(&self, items: &[(u64, u64, usize)], fua: bool) -> KResult<()> {
        for &(lba, phys, len) in items {
            if len > 0 {
                self.write_phys_dma(lba, phys, len, fua)?;
            }
        }
        Ok(())
    }
    
    fn flush(&self) -> KResult<()> { Ok(()) }
    
    fn writable(&self, _lba: u64, _count: u64) -> bool { true }
}


struct PartDev {
    parent: Arc<dyn BlockDevice>,
    start_lba: u64,
    num_blocks: u64,
    name: String,
    /// partition unique GUID from the GPT entry, mixed-endian as stored on
    /// disk; empty for MBR partitions
    part_guid: [u8; 16],
}

impl PartDev {
    fn check_range(&self, lba: u64, byte_len: usize) -> KResult<u64> {
        let bs = self.parent.block_size() as usize;
        if bs == 0 || byte_len % bs != 0 {
            return Err(EINVAL);
        }
        let nblks = (byte_len / bs) as u64;
        let end = lba.checked_add(nblks).ok_or(EINVAL)?;
        if end > self.num_blocks {
            return Err(EINVAL);
        }
        self.start_lba.checked_add(lba).ok_or(EINVAL)
    }
}

impl BlockDevice for PartDev {
    fn name(&self) -> &str { &self.name }
    fn block_size(&self) -> u32 { self.parent.block_size() }
    fn num_blocks(&self) -> u64 { self.num_blocks }
    fn read_blocks(&self, lba: u64, buf: &mut [u8]) -> KResult<()> {
        if buf.is_empty() { return Ok(()); }
        let phys = self.check_range(lba, buf.len())?;
        self.parent.read_blocks(phys, buf)
    }
    fn write_blocks(&self, lba: u64, buf: &[u8]) -> KResult<()> {
        if buf.is_empty() { return Ok(()); }
        let phys = self.check_range(lba, buf.len())?;
        self.parent.write_blocks(phys, buf)
    }
    fn write_blocks_fua(&self, lba: u64, buf: &[u8]) -> KResult<()> {
        if buf.is_empty() { return Ok(()); }
        let phys = self.check_range(lba, buf.len())?;
        self.parent.write_blocks_fua(phys, buf)
    }
    fn read_pages_dma(&self, lba: u64, pfns: &[usize]) -> KResult<()> {
        if pfns.is_empty() { return Ok(()); }
        let phys = self.check_range(lba, pfns.len() * 4096)?;
        self.parent.read_pages_dma(phys, pfns)
    }
    fn write_phys_dma(&self, lba: u64, phys: u64, len: usize, fua: bool) -> KResult<()> {
        if len == 0 { return Ok(()); }
        let start = self.check_range(lba, len)?;
        self.parent.write_phys_dma(start, phys, len, fua)
    }
    fn write_phys_batch(&self, items: &[(u64, u64, usize)], fua: bool) -> KResult<()> {
        if items.is_empty() { return Ok(()); }
        let mut translated: Vec<(u64, u64, usize)> = Vec::with_capacity(items.len());
        for &(lba, phys, len) in items {
            if len == 0 { continue; }
            let start = self.check_range(lba, len)?;
            translated.push((start, phys, len));
        }
        if translated.is_empty() { return Ok(()); }
        self.parent.write_phys_batch(&translated, fua)
    }
    fn flush(&self) -> KResult<()> { self.parent.flush() }
    fn writable(&self, lba: u64, count: u64) -> bool {
        lba.checked_add(count).is_some_and(|e| e <= self.num_blocks) && self.parent.writable(self.start_lba + lba, count)
    }
}

#[inline]
fn u32_le(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
#[inline]
fn u64_le(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3], b[o + 4], b[o + 5], b[o + 6], b[o + 7]])
}

fn part_dev_name(parent_name: &str, part_num: u64) -> String {
    if parent_name.as_bytes().last().map(|b| b.is_ascii_digit()).unwrap_or(false) {
        format!("{}p{}", parent_name, part_num)
    } else {
        format!("{}{}", parent_name, part_num)
    }
}

struct BlkInode {
    dev: Arc<dyn BlockDevice>,
    major: u64,
    minor: u64,
    ino: u64,
}

impl Inode for BlkInode {
    fn stat(&self) -> Stat {
        let sz = self.dev.num_blocks() * self.dev.block_size() as u64;
        Stat {
            dev: 5,
            ino: self.ino,
            mode: S_IFBLK | 0o660,
            nlink: 1,
            rdev: mkdev(self.major, self.minor),
            size: sz,
            blksize: self.dev.block_size(),
            blocks: sz / 512,
            ..Default::default()
        }
    }
    fn kind(&self) -> u32 { S_IFBLK }
    fn seekable(&self) -> bool { true }
    fn read_at(&self, off: u64, buf: &mut IoBuf, _f: Option<&File>) -> KResult<usize> {
        let bs = self.dev.block_size() as u64;
        let total = self.dev.num_blocks() * bs;
        if off >= total || buf.len() == 0 { return Ok(0) }
        let want = buf.len().min((total - off) as usize);
        let max_chunk = (256 * 1024).max(bs as usize);
        let mut done = 0usize;
        let mut kbuf = vec![0u8; max_chunk.min(want + bs as usize * 2).max(bs as usize)];
        while done < want {
            let cur_off = off + done as u64;
            let lba = cur_off / bs;
            let in_blk = (cur_off % bs) as usize;
            let rem = want - done;
            let nblks = ((in_blk + rem + bs as usize - 1) / bs as usize).min(kbuf.len() / bs as usize);
            let io_len = nblks * bs as usize;
            self.dev.read_blocks(lba, &mut kbuf[..io_len])?;
            let copy = rem.min(io_len - in_blk);
            buf.put(done, &kbuf[in_blk..in_blk + copy])?;
            done += copy;
        }
        Ok(done)
    }
    fn write_at(&self, off: u64, src: &IoSrc, _f: Option<&File>) -> KResult<usize> {
        let bs = self.dev.block_size() as u64;
        let total = self.dev.num_blocks() * bs;
        if off >= total || src.len() == 0 { return Ok(0) }
        let want = src.len().min((total - off) as usize);
        let max_chunk = (256 * 1024).max(bs as usize);
        let mut done = 0usize;
        let mut kbuf = vec![0u8; max_chunk.min(want + bs as usize * 2).max(bs as usize)];
        while done < want {
            let cur_off = off + done as u64;
            let lba = cur_off / bs;
            let in_blk = (cur_off % bs) as usize;
            let rem = want - done;
            let nblks = ((in_blk + rem + bs as usize - 1) / bs as usize).min(kbuf.len() / bs as usize);
            let io_len = nblks * bs as usize;
            let copy = rem.min(io_len - in_blk);
            if in_blk != 0 || (in_blk + copy) != io_len {
                self.dev.read_blocks(lba, &mut kbuf[..io_len])?;
            }
            src.get(done, &mut kbuf[in_blk..in_blk + copy])?;
            self.dev.write_blocks(lba, &kbuf[..io_len])?;
            done += copy;
        }
        Ok(done)
    }
    fn ioctl(&self, _f: &File, cmd: u32, arg: u64) -> KResult<i64> {
        let bs = self.dev.block_size();
        let bytes = self.dev.num_blocks() * bs as u64;
        match cmd {
            BLKGETSIZE64 => { uaccess::write(arg, &bytes)?; Ok(0) }
            BLKGETSIZE => { uaccess::write(arg, &(bytes / 512))?; Ok(0) }
            BLKSSZGET | BLKBSZGET => { uaccess::write(arg, &(bs as i32))?; Ok(0) }
            _ => Err(ENOTTY),
        }
    }
    fn as_any(&self) -> &dyn Any { self }
}

static DISKS: SpinLock<Vec<Arc<BlkInode>>> = SpinLock::new(Vec::new());
static NEXT_SD: SpinLock<usize> = SpinLock::new(0);

pub fn open_blk(rdev: u64) -> KResult<Arc<dyn Inode>> {
    let maj = rdev >> 8;
    let min = rdev & 0xff;
    let disks = DISKS.lock();
    disks
        .iter()
        .find(|d| d.major == maj && d.minor == min)
        .cloned()
        .map(|d| d as Arc<dyn Inode>)
        .ok_or(ENXIO)
}


/// (partition GUID as stored in the GPT entry, /dev/ name) for every GPT
/// partition seen so far; lets root=PARTUUID=... find the right disk
/// regardless of nvme/sd naming on real hardware.
static PART_GUIDS: SpinLock<Vec<([u8; 16], String)>> = SpinLock::new(Vec::new());

/// Convert a textual PARTUUID (8-4-4-4-12 hex) into the 16 raw bytes as they
/// are stored in a GPT entry (first three fields little-endian).
pub fn partuuid_to_raw(s: &str) -> Option<[u8; 16]> {
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() != 5
        || parts[0].len() != 8
        || parts[1].len() != 4
        || parts[2].len() != 4
        || parts[3].len() != 4
        || parts[4].len() != 12
    {
        return None;
    }
    let mut raw = [0u8; 16];
    for (i, pair) in parts[0].as_bytes().rchunks(2).enumerate() {
        raw[i] = u8::from_str_radix(core::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    for (i, pair) in parts[1].as_bytes().rchunks(2).enumerate() {
        raw[4 + i] = u8::from_str_radix(core::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    for (i, pair) in parts[2].as_bytes().rchunks(2).enumerate() {
        raw[6 + i] = u8::from_str_radix(core::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    for (i, chunk) in parts[3].as_bytes().chunks(2).enumerate() {
        raw[8 + i] = u8::from_str_radix(core::str::from_utf8(chunk).ok()?, 16).ok()?;
    }
    for (i, chunk) in parts[4].as_bytes().chunks(2).enumerate() {
        raw[10 + i] = u8::from_str_radix(core::str::from_utf8(chunk).ok()?, 16).ok()?;
    }
    Some(raw)
}

/// Find a block device by partition GUID (root=PARTUUID=... support).
pub fn lookup_by_partuuid(text: &str) -> KResult<Arc<dyn BlockDevice>> {
    let want = partuuid_to_raw(text).ok_or(EINVAL)?;
    for (guid, name) in PART_GUIDS.lock().iter() {
        if *guid == want {
            return lookup_by_path(alloc::format!("/dev/{}", name).as_bytes());
        }
    }
    Err(ENXIO)
}

/// List every registered block device path (for boot diagnostics).
pub fn list_devices() -> alloc::vec::Vec<String> {
    let disks = DISKS.lock();
    let mut names = alloc::vec::Vec::new();
    for d in disks.iter() {
        // recover the /dev name from the mknod we created: scan devtmpfs
        // would be slow; instead keep it simple and return major:minor
        names.push(alloc::format!("{}:{}", d.major, d.minor));
    }
    names
}

pub fn lookup_by_path(path: &[u8]) -> KResult<Arc<dyn BlockDevice>> {
    let inode = fs::resolve_inode(None, path, true)?;
    let st = inode.stat();
    if (st.mode & fs::S_IFMT) != S_IFBLK {
        return Err(EINVAL);
    }
    let maj = st.rdev >> 8;
    let min = st.rdev & 0xff;
    let disks = DISKS.lock();
    disks
        .iter()
        .find(|d| d.major == maj && d.minor == min)
        .map(|d| d.dev.clone())
        .ok_or(ENXIO)
}

fn register_one(dev_name: &str, major: u64, minor: u64, dev: Arc<dyn BlockDevice>) {
    let inode = Arc::new(BlkInode {
        dev: dev.clone(),
        major,
        minor,
        ino: fs::alloc_ino(),
    });
    DISKS.lock().push(inode);
    let _ = fs::dev::mknod(dev_name.as_bytes(), S_IFBLK | 0o660, mkdev(major, minor));
    let mib = (dev.num_blocks() * dev.block_size() as u64) / (1024 * 1024);
    crate::println!(
        "blk: /dev/{} -> {} ({} sectors x {} B, {} MiB)",
        dev_name, dev.name(), dev.num_blocks(), dev.block_size(), mib
    );
}


fn scan_partitions(dev_name: &str, major: u64, base_minor: u64, dev: &Arc<dyn BlockDevice>) {
    let bs = dev.block_size() as usize;
    let total = dev.num_blocks();
    if bs < 512 || total < 3 {
        return;
    }

    
    let mut lba1 = vec![0u8; bs];
    if dev.read_blocks(1, &mut lba1).is_ok() && &lba1[0..8] == b"EFI PART" {
        let hdr_sz = u32_le(&lba1, 12) as usize;
        let part_lba = u64_le(&lba1, 72);
        let num_entries = (u32_le(&lba1, 80) as usize).min(128);
        let entry_size = u32_le(&lba1, 84) as usize;
        if hdr_sz >= 92 && entry_size >= 128 && entry_size <= 4096 && num_entries > 0 && part_lba >= 2 {
            let n_lbas = (num_entries * entry_size).div_ceil(bs);
            if part_lba.checked_add(n_lbas as u64).map_or(false, |e| e <= total) {
                let mut tbl = vec![0u8; n_lbas * bs];
                if dev.read_blocks(part_lba, &mut tbl).is_ok() {
                    for i in 0..num_entries {
                        let off = i * entry_size;
                        let e = &tbl[off..off + 128];
                        if e[0..16].iter().all(|&b| b == 0) {
                            continue;
                        }
                        let first_lba = u64_le(e, 32);
                        let last_lba = u64_le(e, 40);
                        if first_lba == 0 || last_lba < first_lba || last_lba >= total {
                            continue;
                        }
                        let part_num = (i + 1) as u64;
                        if part_num > 15 || base_minor + part_num > 255 {
                            continue;
                        }
                        let mut guid = [0u8; 16];
                        guid.copy_from_slice(&e[16..32]);
                        let pdev = Arc::new(PartDev {
                            parent: dev.clone(),
                            start_lba: first_lba,
                            num_blocks: last_lba - first_lba + 1,
                            name: format!("{} [GPT #{}]", dev.name(), part_num),
                            part_guid: guid,
                        });
                        let pname = part_dev_name(dev_name, part_num);
                        register_one(&pname, major, base_minor + part_num, pdev);
                        PART_GUIDS.lock().push((guid, pname.clone()));
                    }
                }
            }
        }
        return;
    }

    
    let mut lba0 = vec![0u8; bs];
    if dev.read_blocks(0, &mut lba0).is_err() {
        return;
    }
    if lba0[510] != 0x55 || lba0[511] != 0xAA {
        return;
    }
    
    if &lba0[82..87] == b"FAT32" || &lba0[54..57] == b"FAT" {
        return;
    }
    
    for i in 0..4 {
        let status = lba0[446 + i * 16];
        if status != 0x00 && status != 0x80 {
            return;
        }
    }
    for i in 0..4 {
        let off = 446 + i * 16;
        let ptype = lba0[off + 4];
        if ptype == 0 || ptype == 0xEE {
            continue;
        }
        let start_lba = u32_le(&lba0, off + 8) as u64;
        let count = u32_le(&lba0, off + 12) as u64;
        if start_lba == 0 || count == 0 {
            continue;
        }
        if start_lba.checked_add(count).map_or(true, |e| e > total) {
            continue;
        }
        let part_num = (i + 1) as u64;
        if base_minor + part_num > 255 {
            continue;
        }
        let pdev = Arc::new(PartDev {
            parent: dev.clone(),
            start_lba,
            num_blocks: count,
            name: format!("{} [MBR #{}]", dev.name(), part_num),
            part_guid: [0u8; 16],
        });
        let pname = part_dev_name(dev_name, part_num);
        register_one(&pname, major, base_minor + part_num, pdev);
    }
}



pub fn register_named(dev_name: &str, major: u64, minor: u64, dev: Arc<dyn BlockDevice>) -> String {
    register_one(dev_name, major, minor, dev.clone());
    scan_partitions(dev_name, major, minor, &dev);
    String::from(dev_name)
}


pub fn register(dev: Arc<dyn BlockDevice>) -> String {
    let mut n = NEXT_SD.lock();
    let idx = *n;
    *n += 1;
    drop(n);
    let letter = (b'a' + (idx as u8).min(25)) as char;
    let dev_name = format!("sd{}", letter);
    register_named(&dev_name, 8, (idx as u64) * 16, dev)
}
