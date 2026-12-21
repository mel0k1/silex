//! AHCI (SATA) host driver: PCI class 010601, polling completion, no MSI.
//! Ports with a present ATA device become BlockDevice named sda/sdb/... via
//! blk::register_named, so GPT partition scan and ext4 mount work unchanged.
//!
//! DMA memory comes straight from the frame allocator (like nvme): heap
//! allocations are not addressable by device DMA.

use crate::alloc::format;
use crate::alloc::string::String;
use crate::arch::cpu::rdtsc;
use crate::blk::{self, BlockDevice};
use crate::errno::{EIO, EINVAL, KResult};
use crate::mm::{frame, p2v, v2p, PHYS_OFFSET};
use crate::sync::SpinLock;
use crate::time::tsc_khz;
use alloc::sync::Arc;

// HBA generic registers (ABAR-relative).
const GHC: u32 = 0x04;
const GHC_AE: u32 = 1 << 31;
const PI: u32 = 0x0c;

// Port registers (0x100 stride from ABAR+0x100).
const P_CLB: u32 = 0x00;
const P_CLBU: u32 = 0x04;
const P_FB: u32 = 0x08;
const P_FBU: u32 = 0x0c;
const P_IS: u32 = 0x10;
const P_IE: u32 = 0x14;
const P_CMD: u32 = 0x18;
const P_TFD: u32 = 0x20;
const P_SIG: u32 = 0x24;
const P_SSTS: u32 = 0x28;
const P_SERR: u32 = 0x30;
const P_CI: u32 = 0x38;
const CMD_ST: u32 = 1 << 0;
const CMD_FRE: u32 = 1 << 4;
const CMD_FR: u32 = 1 << 14;
const CMD_CR: u32 = 1 << 15;
const IS_CLR: u32 = 0xFFFF_FFFF; // W1C all status bits
const SIG_ATA: u32 = 0x0000_0101;

// ATA commands (48-bit LBA forms).
const ATA_READ_DMA_EXT: u8 = 0x25;
const ATA_WRITE_DMA_EXT: u8 = 0x35;
const ATA_FLUSH_CACHE_EXT: u8 = 0xea;
const ATA_IDENTIFY_DEVICE: u8 = 0xec;

const FIS_TYPE_H2D: u8 = 0x27;
// Bit 7 of FIS byte 1 marks a Command FIS ("update command register");
// bits 4..6 must stay zero (PMP field is bits 0..4).
const FIS_FLAG_C: u8 = 1 << 7;

const PORT_COUNT: usize = 32;
const SLOT_COUNT: usize = 32;
const CMD_LIST_SIZE: usize = SLOT_COUNT * 32; // 1024 bytes, one page
const CMD_TABLE_SIZE: usize = 4096; // one page per slot: 128B CFIS + PRDT
const TABLE_ORDER: usize = 5; // 32 pages of command tables
const DMA_CHUNK: usize = 4096; // bounce page size; one PRDT entry per command

fn r32(bar: u64, off: u32) -> u32 {
    unsafe { core::ptr::read_volatile((bar + off as u64) as *const u32) }
}
fn w32(bar: u64, off: u32, v: u32) {
    unsafe { core::ptr::write_volatile((bar + off as u64) as *mut u32, v) }
}

fn ticks_for(ms: u64) -> u64 {
    tsc_khz().max(1) * ms.max(1)
}

/// Allocate `1 << order` DMA-visible, zeroed pages. Returns (phys, virt).
fn dma_page(order: usize) -> Option<(u64, u64)> {
    let pfn = frame::alloc_pages(order)?;
    let pa = (pfn as u64) << 12;
    let va = p2v(pa);
    unsafe { core::ptr::write_bytes(va as *mut u8, 0, 4096usize << order) };
    Some((pa, va))
}

enum Cmd {
    Read,
    Write,
    Flush,
    Identify,
}

struct PortHw {
    abar: u64,
    idx: usize,
    list_va: u64,
    tables_va: u64,
    dma_va: u64, // bounce page: the only buffer the engine touches
}

impl PortHw {
    fn poff(&self, off: u32) -> u32 {
        0x100 + (self.idx as u32) * 0x100 + off
    }
    fn pr(&self, off: u32) -> u32 {
        r32(self.abar, self.poff(off))
    }
    fn pw(&self, off: u32, v: u32) {
        w32(self.abar, self.poff(off), v)
    }

    fn stop_engine(&self) -> bool {
        self.pw(P_CMD, self.pr(P_CMD) & !(CMD_ST | CMD_FRE));
        let dl = rdtsc() + ticks_for(500);
        while self.pr(P_CMD) & (CMD_CR | CMD_FR) != 0 {
            if rdtsc() > dl {
                return false;
            }
            core::hint::spin_loop();
        }
        true
    }

    fn start_engine(&self) -> bool {
        self.pw(P_CMD, self.pr(P_CMD) | CMD_FRE | CMD_ST);
        let dl = rdtsc() + ticks_for(500);
        while self.pr(P_CMD) & CMD_CR == 0 {
            if rdtsc() > dl {
                return false;
            }
            core::hint::spin_loop();
        }
        true
    }
}

pub struct AhciPort {
    hw: SpinLock<PortHw>,
    sectors: u64,
    label: String,
}

impl AhciPort {
    /// Issue one command in slot 0 and poll for completion. `data` is any
    /// kernel slice; the engine always transfers through the per-port bounce
    /// page (caller buffers are not DMA-addressable), copying in/out around
    /// the command.
    fn submit(&self, cmd: Cmd, lba: u64, count: u16, data: &mut [u8]) -> KResult<()> {
        let mut p = self.hw.lock();

        let (opcode, is_write) = match cmd {
            Cmd::Read => (ATA_READ_DMA_EXT, false),
            Cmd::Write => (ATA_WRITE_DMA_EXT, true),
            Cmd::Flush => (ATA_FLUSH_CACHE_EXT, false),
            Cmd::Identify => (ATA_IDENTIFY_DEVICE, false),
        };

        // Clear status, build the command table for slot 0.
        p.pw(P_IS, IS_CLR);
        let tables_pa = p.tables_va - PHYS_OFFSET;
        let tbl = unsafe {
            core::slice::from_raw_parts_mut(p.tables_va as *mut u8, CMD_TABLE_SIZE)
        };
        for b in tbl.iter_mut() {
            *b = 0;
        }
        // Host-to-device register FIS: 16 bytes = 5 dwords (CFL=5).
        tbl[0] = FIS_TYPE_H2D;
        tbl[1] = FIS_FLAG_C;
        tbl[2] = opcode;
        tbl[4] = lba as u8;
        tbl[5] = (lba >> 8) as u8;
        tbl[6] = (lba >> 16) as u8;
        tbl[7] = 0x40; // device register at FIS byte 7: LBA mode bit
        tbl[8] = (lba >> 24) as u8;
        tbl[9] = (lba >> 32) as u8;
        tbl[10] = (lba >> 40) as u8;
        tbl[12] = count as u8;
        tbl[13] = (count >> 8) as u8;

        // Bounce through the port's DMA page: writes copy in before the
        // command, reads copy out after it.
        let dlen = data.len().min(DMA_CHUNK);
        let dma = unsafe { core::slice::from_raw_parts_mut(p.dma_va as *mut u8, DMA_CHUNK) };
        if is_write && dlen > 0 {
            dma[..dlen].copy_from_slice(&data[..dlen]);
        }

        // PRDT: one entry, byte count - 1 in bits 0..21.
        if dlen > 0 {
            let data_pa = p.dma_va - PHYS_OFFSET;
            let prdt = &mut tbl[0x80..0x90];
            prdt[0..4].copy_from_slice(&(data_pa as u32).to_le_bytes());
            prdt[4..8].copy_from_slice(&((data_pa >> 32) as u32).to_le_bytes());
            let dbc = ((dlen as u32) - 1) & 0x3F_FFFF;
            // AHCI_SG: u64 addr, u32 reserved, u32 flags_size (size-1 in
            // bits 0..21, I bit 31).
            prdt[12..16].copy_from_slice(&(dbc | 0x8000_0000).to_le_bytes());
        }

        // Command header slot 0 (32 bytes): u16 opts, u16 prdtl, u32 PRDBC,
        // u64 CTBA. opts: CFL in dwords at bits 0..4, WRITE flag = 1 << 6.
        let list = unsafe { core::slice::from_raw_parts_mut(p.list_va as *mut u8, CMD_LIST_SIZE) };
        for b in list.iter_mut() {
            *b = 0;
        }
        let mut opts: u16 = 5; // CFL: H2D register FIS = 5 dwords
        if is_write {
            opts |= 1 << 6;
        }
        list[0..2].copy_from_slice(&opts.to_le_bytes());
        let prdtl: u16 = if dlen > 0 { 1 } else { 0 };
        list[2..4].copy_from_slice(&prdtl.to_le_bytes());
        list[8..16].copy_from_slice(&tables_pa.to_le_bytes());

        // Issue slot 0 and poll PxCI/PxIS with a 10 s deadline.
        if !p.start_engine() {
            let _ = p.stop_engine();
            return Err(EIO);
        }
        p.pw(P_CI, 1);
        let dl = rdtsc() + ticks_for(10_000);
        let ok = loop {
            let is = p.pr(P_IS);
            if is & (1 << 30) != 0 || p.pr(P_TFD) & 1 != 0 {
                break None;
            }
            if p.pr(P_CI) & 1 == 0 && is & 0x7 != 0 {
                break Some(());
            }
            if rdtsc() > dl {
                break None;
            }
            core::hint::spin_loop();
        };
        p.pw(P_IS, IS_CLR);
        if ok.is_none() {
            p.pw(P_CI, 1);
            let _ = p.stop_engine();
            crate::println!("ahci{}: cmd {:#x} failed, tfd={:#x}", p.idx, opcode, p.pr(P_TFD));
            return Err(EIO);
        }
        if !is_write && dlen > 0 {
            data[..dlen].copy_from_slice(&dma[..dlen]);
        }
        Ok(())
    }
}

impl BlockDevice for AhciPort {
    fn name(&self) -> &str {
        &self.label
    }
    fn block_size(&self) -> u32 {
        512
    }
    fn num_blocks(&self) -> u64 {
        self.sectors
    }
    fn flush(&self) -> KResult<()> {
        self.submit(Cmd::Flush, 0, 0, &mut [])
    }

    fn read_blocks(&self, lba: u64, buf: &mut [u8]) -> KResult<()> {
        if buf.len() % 512 != 0 || lba + (buf.len() / 512) as u64 > self.sectors {
            return Err(EINVAL);
        }
        let mut off = 0usize;
        while off < buf.len() {
            let n = (buf.len() - off).min(DMA_CHUNK) / 512 * 512;
            self.submit(Cmd::Read, lba + (off / 512) as u64, (n / 512) as u16, &mut buf[off..off + n])?;
            off += n;
        }
        Ok(())
    }

    fn write_blocks(&self, lba: u64, buf: &[u8]) -> KResult<()> {
        if buf.len() % 512 != 0 || lba + (buf.len() / 512) as u64 > self.sectors {
            return Err(EINVAL);
        }
        let mut off = 0usize;
        while off < buf.len() {
            let n = (buf.len() - off).min(DMA_CHUNK) / 512 * 512;
            // submit bounces the immutable view through the DMA page; the
            // engine only reads write buffers.
            let mut tmp = unsafe {
                core::slice::from_raw_parts_mut(buf[off..off + n].as_ptr() as *mut u8, n)
            };
            self.submit(Cmd::Write, lba + (off / 512) as u64, (n / 512) as u16, &mut tmp)?;
            off += n;
        }
        Ok(())
    }
}

/// Bring up every AHCI controller (PCI class 010601). Ports with an attached
/// ATA drive register as sda, sdb, ... with GPT/MBR partition scan on top.
pub fn init() {
    let mut next_sd = 0usize;
    for pci in crate::pci::devices() {
        if pci.class != 0x010601 {
            continue;
        }
        if !pci.bars[5].mmio || pci.bars[5].addr == 0 {
            crate::println!("ahci: {} has no ABAR (bar5)", pci.name());
            continue;
        }
        pci.enable();
        let abar = pci.map_bar(5, 0, pci.bars[5].size.max(0x1000).min(0x10000));

        w32(abar, GHC, r32(abar, GHC) | GHC_AE);
        let pmap = r32(abar, PI);
        let mut nport = 0usize;

        for idx in 0..PORT_COUNT {
            if pmap >> idx & 1 == 0 {
                continue;
            }
            let off = 0x100 + idx as u32 * 0x100;
            if r32(abar, off + P_SSTS) & 0xf != 3 {
                continue;
            }
            if r32(abar, off + P_SIG) != SIG_ATA {
                continue; // ATAPI and port multipliers unsupported
            }

            // Per-port DMA memory: command list, FIS receive area, one 4 KiB
            // command table per slot. Frames are DMA-addressable.
            let Some((list_pa, list_va)) = dma_page(0) else {
                crate::println!("ahci{}: dma alloc failed", idx);
                continue;
            };
            let Some((fis_pa, _fis_va)) = dma_page(0) else {
                crate::println!("ahci{}: dma alloc failed", idx);
                continue;
            };
            let Some((tables_pa, tables_va)) = dma_page(TABLE_ORDER) else {
                crate::println!("ahci{}: dma alloc failed", idx);
                continue;
            };
            let Some((_, dma_va)) = dma_page(0) else {
                crate::println!("ahci{}: dma alloc failed", idx);
                continue;
            };

            // Point the port at its structures with the engine stopped.
            w32(abar, off + P_CMD, r32(abar, off + P_CMD) & !(CMD_ST | CMD_FRE));
            w32(abar, off + P_CLB, list_pa as u32);
            w32(abar, off + P_CLBU, (list_pa >> 32) as u32);
            w32(abar, off + P_FB, fis_pa as u32);
            w32(abar, off + P_FBU, (fis_pa >> 32) as u32);
            w32(abar, off + P_SERR, 0xFFFF_FFFF);
            w32(abar, off + P_IS, 0xFFFF_FFFF);
            w32(abar, off + P_IE, 0); // polling: no port interrupts

            let port = AhciPort {
                hw: SpinLock::new(PortHw {
                    abar,
                    idx,
                    list_va,
                    tables_va,
                    dma_va,
                }),
                sectors: 0,
                label: String::new(),
            };

            // IDENTIFY DEVICE: capacity from LBA48 words 100..103 or LBA28
            // words 60..61. The 512-byte reply lands in a scratch frame.
            let Some((_, id_va)) = dma_page(0) else {
                crate::println!("ahci{}: dma alloc failed", idx);
                continue;
            };
            let mut id = unsafe { core::slice::from_raw_parts_mut(id_va as *mut u8, 512) };
            if let Err(e) = port.submit(Cmd::Identify, 0, 0, &mut id) {
                crate::println!("ahci{}: identify failed: {}", idx, e.0);
                continue;
            }
            let lba28 = u32::from_le_bytes([id[120], id[121], id[122], id[123]]) as u64;
            let lba48 = u64::from_le_bytes([
                id[200], id[201], id[202], id[203], id[204], id[205], id[206], id[207],
            ]);
            let mut port = port;
            port.sectors = if lba48 > 0 { lba48 } else { lba28 };
            if port.sectors == 0 {
                crate::println!("ahci{}: zero capacity", idx);
                continue;
            }

            let letter = (b'a' + (next_sd as u8).min(25)) as char;
            let dev_name = String::from(format!("sd{}", letter));
            let dev = Arc::new(port);
            blk::register_named(&dev_name, 8, (next_sd as u64) * 16, dev.clone());
            next_sd += 1;
            nport += 1;
            crate::println!(
                "ahci{}: {} {} sectors ({} MiB)",
                idx,
                dev_name,
                dev.num_blocks(),
                dev.num_blocks() * 512 / (1024 * 1024)
            );
        }
        if nport > 0 {
            crate::println!("ahci: {}: {} drive(s)", pci.name(), nport);
        }
    }
}
