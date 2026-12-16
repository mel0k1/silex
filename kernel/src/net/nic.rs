

use alloc::vec::Vec;
use crate::sync::SpinLock;

pub trait Nic: Sync + Send {
    fn name(&self) -> &'static str;
    fn mac(&self) -> [u8; 6];
    
    fn csum(&self) -> bool;
    
    fn tso_frame(&self) -> Option<usize>;
    
    fn recv(&self, f: &mut dyn FnMut(&[u8])) -> bool;
    
    
    fn send(&self, len: usize, gso: Option<u16>, f: &mut dyn FnMut(&mut [u8])) -> bool;
    fn has_rx(&self) -> bool;
    fn can_send(&self) -> bool;
    
    
    fn flush(&self) {}
    
    
    fn tx_busy(&self) -> bool { false }
    
    fn ipv4_csum(&self) -> bool { false }
    
    fn tso_v6(&self) -> bool { false }
    
    
    fn loan_hooks(&self) -> Option<&'static smoltcp::socket::tcp::LoanHooks> { None }
}

static NICS: SpinLock<Vec<&'static dyn Nic>> = SpinLock::new(Vec::new());

pub fn register(n: &'static dyn Nic) { NICS.lock().push(n) }
pub fn first() -> Option<&'static dyn Nic> { NICS.lock().first().copied() }


pub fn probe(cmdline: &str) {
    crate::virtio_net::probe(cmdline);
    crate::igc::probe(cmdline);
}


pub struct L4 {
    pub v6: bool,
    pub l3: usize,       
    pub l4: usize,       
    pub proto: u8,       
    pub csum_off: usize, 
    pub l4_len: usize,   
    pub hdr_len: usize,  
}


pub fn l4(frame: &[u8]) -> Option<L4> {
    if frame.len() < 34 { return None }
    let (v6, l4, proto, l4_len) = match (frame[12], frame[13]) {
        (0x08, 0x00) => {
            let ihl = ((frame[14] & 0xf) as usize) * 4;
            let tot = u16::from_be_bytes([frame[16], frame[17]]) as usize;
            (false, 14 + ihl, frame[23], tot.saturating_sub(ihl))
        }
        (0x86, 0xdd) if frame.len() >= 54 => (true, 54, frame[20], u16::from_be_bytes([frame[18], frame[19]]) as usize),
        _ => return None,
    };
    let (csum_off, l4h) = match proto {
        6 => { if frame.len() < l4 + 20 { return None } (16, ((frame[l4 + 12] >> 4) as usize) * 4) }
        17 => { if frame.len() < l4 + 8 { return None } (6, 8) }
        _ => return None,
    };
    Some(L4 { v6, l3: 14, l4, proto, csum_off, l4_len, hdr_len: l4 + l4h })
}


pub fn sum16(b: &[u8], mut acc: u32) -> u32 {
    let mut i = 0;
    while i + 1 < b.len() { acc += u16::from_be_bytes([b[i], b[i + 1]]) as u32; i += 2; }
    if i < b.len() { acc += (b[i] as u32) << 8; }
    acc
}
pub fn fold(mut s: u32) -> u16 { while s >> 16 != 0 { s = (s & 0xffff) + (s >> 16); } s as u16 }




pub fn pseudo(frame: &[u8], proto: u8, len: usize) -> u16 {
    let addrs = if frame[12] == 0x86 { &frame[22..54] } else { &frame[26..34] };
    fold(sum16(addrs, 0) + proto as u32 + (len >> 16) as u32 + (len & 0xffff) as u32)
}


pub fn l4_ok(frame: &[u8]) -> bool {
    let Some(x) = l4(frame) else { return true };
    let end = x.l4 + x.l4_len;
    if end > frame.len() { return false }
    
    if !x.v6 && x.proto == 17 && frame[x.l4 + 6] == 0 && frame[x.l4 + 7] == 0 { return true }
    fold(sum16(&frame[x.l4..end], pseudo(frame, x.proto, x.l4_len) as u32)) == 0xffff
}


pub fn ipv4_bad_header(frame: &[u8]) -> bool {
    if frame.len() < 34 || frame[12] != 0x08 || frame[13] != 0x00 { return false }
    let ihl = ((frame[14] & 0xf) as usize) * 4;
    frame.len() < 14 + ihl || fold(sum16(&frame[14..14 + ihl], 0)) != 0xffff
}
