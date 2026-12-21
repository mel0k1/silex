//! Minimal ISO9660 reader over EFI BlockIo.
//!
//! EDK2 firmware does not mount plain ISO9660 as a SimpleFileSystem, so the
//! loader walks the CD volume itself: PVD at LBA 16, then directory records.
//! File names are matched case-insensitively, ignoring any ";1" version
//! suffix that strict writers emit.

use alloc::{vec, vec::Vec};
use uefi::boot::{open_protocol, OpenProtocolAttributes, OpenProtocolParams, ScopedProtocol};
use uefi::prelude::*;
use uefi::proto::media::block::BlockIO;
use uefi::Handle;

fn both32(b: &[u8]) -> u64 {
    // little-endian half of the LE+BE duplicate pair used by ISO9660
    u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64
}

fn read_lba(bio: &mut BlockIO, lba: u64, len: usize) -> Option<Vec<u8>> {
    // CD media uses 2048-byte blocks; probe_root has already matched the
    // "CD001" signature on this device, so the constant is safe here. Large
    // reads are issued in 1 MiB chunks: one read_blocks call per chunk is
    // much faster than per-sector reads, but keeps transfers sane for ATAPI.
    const BS: usize = 2048;
    const CHUNK: usize = 512 * BS; // 1 MiB
    let mut buf = vec![0u8; len.div_ceil(BS) * BS];
    let mut off = 0usize;
    while off < buf.len() {
        let n = buf.len() - off;
        let take = n.min(CHUNK);
        let lbas = take.div_ceil(BS);
        bio.read_blocks(
            bio.media().media_id(),
            lba + (off / BS) as u64,
            &mut buf[off..off + lbas * BS],
        )
        .ok()?;
        off += lbas * BS;
    }
    buf.truncate(len);
    Some(buf)
}

/// Detect an ISO9660 volume on a block device and return the root directory
/// start LBA.
fn probe_root(bio: &mut BlockIO) -> Option<u64> {
    let pvd = read_lba(bio, 16, 2048)?;
    if &pvd[1..6] != b"CD001" || pvd[0] != 1 {
        return None;
    }
    Some(both32(&pvd[156 + 2..156 + 6]))
}

/// One parsed directory record: (lba, size, name_bytes, is_dir)
fn scan_dir(buf: &[u8]) -> Vec<(u64, u64, Vec<u8>, bool)> {
    let mut out = Vec::new();
    let mut off = 0usize;
    while off < buf.len() {
        let rlen = buf[off] as usize;
        if rlen == 0 {
            // records cannot cross a sector boundary
            off = (off.div_ceil(2048)) * 2048;
            if off >= buf.len() {
                break;
            }
            continue;
        }
        let size = both32(&buf[off + 10..off + 14]);
        let lba = both32(&buf[off + 2..off + 6]);
        let flags = buf[off + 25];
        let nl = buf[off + 32] as usize;
        if off + 33 + nl > buf.len() {
            break;
        }
        let name = buf[off + 33..off + 33 + nl].to_vec();
        out.push((lba, size, name, flags & 2 != 0));
        off += rlen;
    }
    out
}

fn norm_name(raw: &[u8]) -> Vec<u8> {
    let mut v = raw.to_vec();
    while v.last().is_some_and(|c| c.is_ascii_digit())
        && v.len() > 2
        && v[v.len() - 2] == b';'
    {
        v.truncate(v.len() - 2);
    }
    for c in v.iter_mut() {
        c.make_ascii_uppercase();
    }
    v
}

/// Read a file by its slash-separated path from the ISO volume that backs
/// `handle` (if it is an ISO9660 CD).
pub fn read_from_iso(handle: Handle, path_parts: &[&str]) -> Option<Vec<u8>> {
    let mut bio: ScopedProtocol<BlockIO> = unsafe {
        open_protocol(
            OpenProtocolParams {
                handle,
                agent: uefi::boot::image_handle(),
                controller: None,
            },
            OpenProtocolAttributes::GetProtocol,
        )
    }
    .ok()?;
    uefi::println!(
        "iso probe: block {} last {} present {}",
        bio.media().block_size(),
        bio.media().last_block(),
        bio.media().is_media_present()
    );
    let root = probe_root(&mut bio)?;
    let mut dir_lba = root;
    for (i, part) in path_parts.iter().enumerate() {
        // walk directory sectors until a zero-length record ends the chain
        let mut buf: Vec<u8> = Vec::new();
        let mut chain_off = 0usize;
        for sec in 0..8u64 {
            buf.extend_from_slice(&read_lba(&mut bio, dir_lba + sec, 2048)?);
            let mut off = chain_off;
            let mut done = false;
            while off < buf.len() {
                let rlen = buf[off] as usize;
                if rlen == 0 {
                    done = true;
                    break;
                }
                off += rlen;
            }
            if done || off < buf.len() {
                break;
            }
            chain_off = off;
        }
        let entries = scan_dir(&buf);
        let want = part.to_ascii_uppercase();
        let mut hit = None;
        for (lba, size, name, is_dir) in entries {
            if norm_name(&name) == want.as_bytes() {
                hit = Some((lba, size, is_dir));
                break;
            }
        }
        let (lba, size, is_dir) = hit?;
        let last = i == path_parts.len() - 1;
        if last {
            if is_dir {
                return None;
            }
            return read_lba(&mut bio, lba, size as usize);
        }
        if !is_dir {
            return None;
        }
        dir_lba = lba;
        let _ = size;
    }
    None
}
