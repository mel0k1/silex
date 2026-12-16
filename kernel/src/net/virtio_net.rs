






use alloc::{sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use crate::mm::{frame, p2v};
use crate::sync::{Once, SpinLock};
use crate::virtio::{Queue, Transport, F_VERSION_1};

const F_CSUM: u64 = 1 << 0;
const F_GUEST_CSUM: u64 = 1 << 1;
const F_MAC: u64 = 1 << 5;
const F_GUEST_TSO4: u64 = 1 << 7;
const F_GUEST_TSO6: u64 = 1 << 8;
const F_HOST_TSO4: u64 = 1 << 11;
const F_HOST_TSO6: u64 = 1 << 12;
const F_STATUS: u64 = 1 << 16;

const HDR: usize = 12; 
const HDR_F_NEEDS_CSUM: u8 = 1;
const GSO_TCPV4: u8 = 1;
const GSO_TCPV6: u8 = 4;


pub const TSO_FRAME: usize = 65536 - HDR;

struct Bufs { pa: Vec<u64>, size: usize }

struct Inner {
    rx: Queue,
    tx: Queue,
    rxb: Bufs,
    txb: Bufs,
    
    
    rx_unkicked: u16,
    tx_unkicked: u16,
    
    spare: Vec<u64>,
}



const SPARES: usize = 64;




static CUR_LO: AtomicUsize = AtomicUsize::new(0);
static CUR_HI: AtomicUsize = AtomicUsize::new(0);
static CUR_PA: AtomicU64 = AtomicU64::new(0);
static CUR_SPARE: AtomicU64 = AtomicU64::new(0);




fn loan_take(payload: &[u8]) -> Option<usize> {
    let a = payload.as_ptr() as usize;
    if a < CUR_LO.load(Ordering::Relaxed) || a + payload.len() > CUR_HI.load(Ordering::Relaxed)
        || CUR_SPARE.load(Ordering::Relaxed) != 0 { return None }
    let spare = get()?.inner.lock().spare.pop()?;
    CUR_SPARE.store(spare, Ordering::Relaxed);
    Some(CUR_PA.load(Ordering::Relaxed) as usize)
}
fn loan_release(token: usize) {
    if let Some(d) = get() { d.inner.lock().spare.push(token as u64) }
}
static LOAN_HOOKS: smoltcp::socket::tcp::LoanHooks = smoltcp::socket::tcp::LoanHooks { take: loan_take, release: loan_release };

pub struct NetDev {
    pub mac: [u8; 6],
    
    pub csum: bool,
    pub tso: bool,
    pub tso6: bool,
    
    loans: bool,
    inner: SpinLock<Inner>,
    pub pending: AtomicBool,
    
    rx_flags: usize,
    tx_flags: usize,
    
    
    
    armed: AtomicBool,
    _t: Transport,
}

fn set_flag(p: usize, no_irq: bool) {
    unsafe { core::ptr::write_volatile(p as *mut u16, no_irq as u16) };
    core::sync::atomic::fence(Ordering::SeqCst);
}

static DEV: Once<Arc<NetDev>> = Once::new();
pub fn get() -> Option<&'static Arc<NetDev>> { DEV.try_get() }


fn alloc_bufs(n: usize, size: usize) -> Option<Bufs> {
    let mut pa = Vec::with_capacity(n);
    if size >= 4096 {
        let order = (size / 4096).trailing_zeros() as usize;
        for _ in 0..n {
            let pfn = frame::alloc_pages(order)?;
            frame::zero_pages(pfn, 1 << order);
            pa.push((pfn as u64) << 12);
        }
    } else {
        let per = 4096 / size;
        while pa.len() < n {
            let p = (frame::alloc_zeroed()? as u64) << 12;
            for k in 0..per { pa.push(p + (k * size) as u64); }
        }
        pa.truncate(n);
    }
    Some(Bufs { pa, size })
}

fn irq() {
    if let Some(d) = get() {
        
        set_flag(d.rx_flags, true);
        set_flag(d.tx_flags, true);
        d.armed.store(false, Ordering::Relaxed);
        d.pending.store(true, Ordering::Release);
        crate::inet::wake();
    }
}



pub fn probe(cmdline: &str) {
    
    
    let Some(pci) = crate::pci::devices().iter().find(|d| d.vendor == 0x1af4 && (d.device == 0x1041 || d.device == 0x1000)).cloned() else { return };
    let Some(t) = Transport::new(pci.clone()) else { crate::println!("virtio-net: no modern interface"); return };
    let mut want = F_VERSION_1 | F_MAC | F_STATUS | F_CSUM | F_GUEST_CSUM | F_HOST_TSO4 | F_GUEST_TSO4 | F_HOST_TSO6 | F_GUEST_TSO6;
    if cmdline.split(' ').any(|a| a == "virtio_net.guest_tso=0") { want &= !(F_GUEST_TSO4 | F_GUEST_TSO6) }
    let Some(feat) = t.negotiate(want) else { crate::println!("virtio-net: feature negotiation failed"); return };
    let csum = feat & (F_CSUM | F_GUEST_CSUM) == F_CSUM | F_GUEST_CSUM;
    let tso = csum && feat & F_HOST_TSO4 != 0;
    let tso6 = tso && feat & F_HOST_TSO6 != 0;
    let gtso = feat & (F_GUEST_TSO4 | F_GUEST_TSO6) != 0;
    let Some(vec) = crate::irq::alloc_msi(irq) else { return };
    
    if !pci.enable_msix(&[vec]) { crate::println!("virtio-net: no MSI-X"); return }
    t.config_msix(0xffff);
    
    let (rxn, rxsz) = if gtso { (64, 128 * 1024) } else { (256, 2048) };
    let (txn, txsz) = if tso { (128, 64 * 1024) } else { (256, 2048) };
    let (Some(mut rx), Some(tx)) = (t.queue(0, rxn, 0), t.queue(1, txn, 0)) else { return };
    let mut mac = [0u8; 6];
    if feat & F_MAC != 0 { for (i, m) in mac.iter_mut().enumerate() { *m = unsafe { core::ptr::read_volatile((t.device + i as u64) as *const u8) } } }
    let (Some(rxb), Some(txb)) = (alloc_bufs(rx.size() as usize, rxsz), alloc_bufs(tx.size() as usize, txsz)) else { return };
    
    let spare = if gtso { alloc_bufs(SPARES, rxsz).map(|b| b.pa).unwrap_or_default() } else { Vec::new() };
    
    for i in 0..rx.size() as usize {
        let Some(id) = rx.push(&[], &[(rxb.pa[i], rxsz as u32)]) else { return };
        debug_assert_eq!(id as usize, i);
    }
    t.ready();
    rx.kick();
    crate::println!("virtio-net: {} mac {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} msi {} csum {} tso {} tso6 {} gtso {}",
        pci.name(), mac[0], mac[1], mac[2], mac[3], mac[4], mac[5], vec, csum, tso, tso6, gtso);
    let (rx_flags, tx_flags) = (rx.avail_flags() as usize, tx.avail_flags() as usize);
    set_flag(tx_flags, true);
    DEV.set(Arc::new(NetDev { mac, csum, tso, tso6, loans: !spare.is_empty(), inner: SpinLock::new(Inner { rx, tx, rxb, txb, rx_unkicked: 0, tx_unkicked: 0, spare }),
        pending: AtomicBool::new(false), rx_flags, tx_flags, armed: AtomicBool::new(true), _t: t }));
    crate::nic::register(&**DEV.get());
}




fn offload_header(hdr: &mut [u8], frame: &mut [u8], gso: Option<u16>) {
    hdr.fill(0);
    let Some(x) = crate::nic::l4(frame) else { return };
    let p = crate::nic::pseudo(frame, x.proto, x.l4_len);
    if x.proto == 17 && p == 0 { return }
    let at = x.l4 + x.csum_off;
    frame[at..at + 2].copy_from_slice(&p.to_be_bytes());
    hdr[0] = HDR_F_NEEDS_CSUM;
    hdr[6..8].copy_from_slice(&(x.l4 as u16).to_le_bytes());       
    hdr[8..10].copy_from_slice(&(x.csum_off as u16).to_le_bytes()); 
    if let (Some(mss), 6) = (gso, x.proto) {
        hdr[1] = if x.v6 { GSO_TCPV6 } else { GSO_TCPV4 };
        hdr[2..4].copy_from_slice(&(x.hdr_len as u16).to_le_bytes()); 
        hdr[4..6].copy_from_slice(&mss.to_le_bytes());                
    }
}

impl NetDev {
    
    
    
    pub fn recv<R>(&self, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        let (id, pa, len, size) = {
            let mut g = self.inner.lock();
            let (id, len) = g.rx.pop()?;
            let size = g.rxb.size;
            (id, g.rxb.pa[id as usize], (len as usize).min(size), size)
        };
        
        
        let frame = unsafe { core::slice::from_raw_parts(p2v(pa + HDR as u64) as *const u8, len.saturating_sub(HDR)) };
        CUR_LO.store(frame.as_ptr() as usize, Ordering::Relaxed);
        CUR_HI.store(frame.as_ptr() as usize + frame.len(), Ordering::Relaxed);
        CUR_PA.store(pa, Ordering::Relaxed);
        let r = f(frame);
        CUR_HI.store(0, Ordering::Relaxed);
        CUR_LO.store(0, Ordering::Relaxed);
        let spare = CUR_SPARE.swap(0, Ordering::Relaxed);
        let mut g = self.inner.lock();
        let pa = if spare != 0 { g.rxb.pa[id as usize] = spare; spare } else { pa };
        if let Some(nid) = g.rx.push(&[], &[(pa, size as u32)]) {
            
            if nid != id { g.rxb.pa.swap(nid as usize, id as usize); }
            g.rx_unkicked += 1;
            
            
            if g.rx_unkicked >= 8 { g.rx.kick(); g.rx_unkicked = 0; }
        }
        Some(r)
    }

    
    
    pub fn send<R>(&self, len: usize, gso: Option<u16>, f: impl FnOnce(&mut [u8]) -> R) -> Option<R> {
        let mut g = self.inner.lock();
        while g.tx.pop().is_some() {}
        if g.tx.num_free == 0 || len + HDR > g.txb.size { return None }
        
        let id = g.tx.peek_free();
        let pa = g.txb.pa[id as usize];
        let buf = unsafe { core::slice::from_raw_parts_mut(p2v(pa) as *mut u8, HDR + len) };
        let (hdr, frame) = buf.split_at_mut(HDR);
        let r = f(frame);
        if self.csum { offload_header(hdr, frame, gso) } else { hdr.fill(0) }
        let got = g.tx.push(&[(pa, (HDR + len) as u32)], &[])?;
        debug_assert_eq!(got, id);
        g.tx_unkicked += 1;
        if g.tx_unkicked >= 32 { g.tx.kick(); g.tx_unkicked = 0; }
        Some(r)
    }

}

impl crate::nic::Nic for NetDev {
    fn name(&self) -> &'static str { "virtio-net" }
    fn mac(&self) -> [u8; 6] { self.mac }
    fn csum(&self) -> bool { self.csum }
    fn tso_frame(&self) -> Option<usize> { if self.tso { Some(TSO_FRAME) } else { None } }
    fn tso_v6(&self) -> bool { self.tso6 }
    fn loan_hooks(&self) -> Option<&'static smoltcp::socket::tcp::LoanHooks> {
        if self.loans { Some(&LOAN_HOOKS) } else { None }
    }
    fn recv(&self, f: &mut dyn FnMut(&[u8])) -> bool { NetDev::recv(self, f).is_some() }
    fn send(&self, len: usize, gso: Option<u16>, f: &mut dyn FnMut(&mut [u8])) -> bool { NetDev::send(self, len, gso, f).is_some() }
    fn can_send(&self) -> bool { let g = self.inner.lock(); g.tx.num_free > 0 || g.tx.has_used() }
    fn has_rx(&self) -> bool {
        let g = self.inner.lock();
        if g.rx.has_used() { return true }
        
        
        if !self.armed.swap(true, Ordering::Relaxed) {
            set_flag(self.rx_flags, false);
            return g.rx.has_used();
        }
        false
    }
    fn tx_busy(&self) -> bool {
        let mut g = self.inner.lock();
        while g.tx.pop().is_some() {}
        if g.tx.num_free == g.tx.size() { return false }
        
        set_flag(self.tx_flags, false);
        while g.tx.pop().is_some() {}
        g.tx.num_free < g.tx.size()
    }
    fn flush(&self) {
        let mut g = self.inner.lock();
        if g.tx_unkicked > 0 { g.tx.kick(); g.tx_unkicked = 0; }
        if g.rx_unkicked > 0 { g.rx.kick(); g.rx_unkicked = 0; }
    }
}
