





use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use crate::input::{
    self, InputDevice, InputId, BUS_USB, EV_KEY, EV_REL, REL_HWHEEL, REL_WHEEL, REL_X, REL_Y,
};
use crate::sync::SpinLock;
use super::hid_parse::{extract_bit, extract_bits, parse_mouse_report_desc, MouseLayout};
use super::xhci::{Xhci, EP_INTR_IN};


static HID_TO_KEY: [u16; 128] = [
    0,   0,   0,   0,   30,  48,  46,  32,  
    18,  33,  34,  35,  23,  36,  37,  38,  
    50,  49,  24,  25,  16,  19,  31,  20,  
    22,  47,  17,  45,  21,  44,  2,   3,   
    4,   5,   6,   7,   8,   9,   10,  11,  
    28,  1,   14,  15,  57,  12,  13,  26,  
    27,  43,  43,  39,  40,  41,  51,  52,  
    53,  58,  59,  60,  61,  62,  63,  64,  
    65,  66,  67,  68,  87,  88,  99,  70,  
    119, 110, 102, 104, 111, 107, 109, 106, 
    105, 108, 103, 69,  98,  55,  74,  78,  
    96,  79,  80,  81,  75,  76,  77,  71,  
    72,  73,  82,  83,  86,  127, 116, 117, 
    183, 184, 185, 186, 187, 188, 189, 190, 
    191, 192, 193, 194, 0,   0,   0,   0,   
    0,   0,   0,   0,   0,   0,   0,   0,   
];


static MOD_KEYS: [u16; 8] = [29, 42, 56, 125, 97, 54, 100, 126];

enum HidKind {
    Keyboard { prev: [u8; 8], caps: bool },
    Mouse { layout: MouseLayout, prev_btns: u8 },
}

struct HidInst {
    slot: u8,
    dci: u8,
    dev: Arc<InputDevice>,
    kind: HidKind,
}

static HIDS: SpinLock<Vec<HidInst>> = SpinLock::new(Vec::new());


fn hid_to_vt_bytes(usage: u8, mods: u8, caps: bool, out: &mut [u8; 8]) -> usize {
    let shift = (mods & 0x22) != 0; 
    let ctrl  = (mods & 0x11) != 0; 
    let alt   = (mods & 0x44) != 0; 

    
    let seq: Option<&[u8]> = match usage {
        0x28 => Some(b"\r"),        
        0x29 => Some(b"\x1b"),      
        0x2a => Some(b"\x7f"),      
        0x2b => Some(b"\t"),        
        0x3a => Some(b"\x1b[[A"),   
        0x3b => Some(b"\x1b[[B"),   
        0x3c => Some(b"\x1b[[C"),   
        0x3d => Some(b"\x1b[[D"),   
        0x3e => Some(b"\x1b[[E"),   
        0x3f => Some(b"\x1b[17~"),  
        0x40 => Some(b"\x1b[18~"),  
        0x41 => Some(b"\x1b[19~"),  
        0x42 => Some(b"\x1b[20~"),  
        0x43 => Some(b"\x1b[21~"),  
        0x44 => Some(b"\x1b[23~"),  
        0x45 => Some(b"\x1b[24~"),  
        0x49 => Some(b"\x1b[2~"),   
        0x4a => Some(b"\x1b[1~"),   
        0x4b => Some(b"\x1b[5~"),   
        0x4c => Some(b"\x1b[3~"),   
        0x4d => Some(b"\x1b[4~"),   
        0x4e => Some(b"\x1b[6~"),   
        0x4f => Some(b"\x1b[C"),    
        0x50 => Some(b"\x1b[D"),    
        0x51 => Some(b"\x1b[B"),    
        0x52 => Some(b"\x1b[A"),    
        0x58 => Some(b"\r"),        
        _ => None,
    };
    if let Some(s) = seq {
        let n = s.len().min(out.len());
        out[..n].copy_from_slice(&s[..n]);
        return n;
    }

    
    let ch: Option<u8> = match usage {
        0x04..=0x1d => {
            let base = b'a' + (usage - 0x04);
            if ctrl { Some(usage - 0x03) } 
            else if shift ^ caps { Some(base - 32) }
            else { Some(base) }
        }
        0x1e..=0x27 => {
            const UNSH: [u8; 10] = *b"1234567890";
            const SHFT: [u8; 10] = *b"!@#$%^&*()";
            let i = (usage - 0x1e) as usize;
            Some(if shift { SHFT[i] } else { UNSH[i] })
        }
        0x2c => Some(if ctrl { 0 } else { b' ' }), 
        0x2d => Some(if ctrl { 0x1f } else if shift { b'_' } else { b'-' }),
        0x2e => Some(if shift { b'+' } else { b'=' }),
        0x2f => Some(if ctrl { 0x1b } else if shift { b'{' } else { b'[' }),
        0x30 => Some(if ctrl { 0x1d } else if shift { b'}' } else { b']' }),
        0x31 | 0x32 => Some(if ctrl { 0x1c } else if shift { b'|' } else { b'\\' }),
        0x33 => Some(if shift { b':' } else { b';' }),
        0x34 => Some(if shift { b'"' } else { b'\'' }),
        0x35 => Some(if shift { b'~' } else { b'`' }),
        0x36 => Some(if shift { b'<' } else { b',' }),
        0x37 => Some(if shift { b'>' } else { b'.' }),
        0x38 => Some(if shift { b'?' } else { b'/' }),
        0x54 => Some(b'/'),
        0x55 => Some(b'*'),
        0x56 => Some(b'-'),
        0x57 => Some(b'+'),
        0x59..=0x61 => Some(b'1' + (usage - 0x59)),
        0x62 => Some(b'0'),
        0x63 => Some(b'.'),
        _ => None,
    };
    let Some(c) = ch else { return 0 };
    if alt {
        out[0] = 0x1b;
        out[1] = c;
        2
    } else {
        out[0] = c;
        1
    }
}

fn on_hid_report(slot: u8, dci: u8, data: &[u8]) {
    let mut vt_feed = [0u8; 48];
    let mut vt_len = 0usize;
    let grabbed;
    {
        let mut hids = HIDS.lock();
        let Some(h) = hids.iter_mut().find(|x| x.slot == slot && x.dci == dci) else { return };
        grabbed = h.dev.grabbed();
        match &mut h.kind {
            HidKind::Keyboard { prev, caps } => {
                
                
                
                if data.len() != 8 || data[1] != 0 { return }
                let mut cur = [0u8; 8];
                cur.copy_from_slice(&data[..8]);
                if cur[2] == 1 && cur[3] == 1 { return }
                let mut changed = false;
                let mod_diff = cur[0] ^ prev[0];
                for bit in 0..8 {
                    if mod_diff & (1 << bit) != 0 {
                        let pressed = if cur[0] & (1 << bit) != 0 { 1 } else { 0 };
                        h.dev.push(EV_KEY, MOD_KEYS[bit], pressed);
                        changed = true;
                    }
                }
                for &old_k in &prev[2..8] {
                    if old_k >= 4 && (old_k as usize) < HID_TO_KEY.len() && !cur[2..8].contains(&old_k) {
                        let code = HID_TO_KEY[old_k as usize];
                        if code != 0 { h.dev.push(EV_KEY, code, 0); changed = true; }
                    }
                }
                for &new_k in &cur[2..8] {
                    if new_k >= 4 && (new_k as usize) < HID_TO_KEY.len() && !prev[2..8].contains(&new_k) {
                        if new_k == 0x39 { *caps = !*caps; } 
                        let code = HID_TO_KEY[new_k as usize];
                        if code != 0 { h.dev.push(EV_KEY, code, 1); changed = true; }
                        let mut tmp = [0u8; 8];
                        let n = hid_to_vt_bytes(new_k, cur[0], *caps, &mut tmp);
                        if n > 0 && vt_len + n <= vt_feed.len() {
                            vt_feed[vt_len..vt_len + n].copy_from_slice(&tmp[..n]);
                            vt_len += n;
                        }
                    }
                }
                *prev = cur;
                if changed { h.dev.sync(); }
            }
            HidKind::Mouse { layout, prev_btns } => {
                let payload = if let Some(rid) = layout.report_id {
                    if data.is_empty() || data[0] != rid { return }
                    &data[1..]
                } else {
                    data
                };
                if payload.is_empty() { return }
                let mut btns = 0u8;
                let mut changed = false;
                for bi in 0..8usize {
                    if let Some((bit_off, code)) = layout.buttons[bi] {
                        let now = extract_bit(payload, bit_off);
                        if now != 0 { btns |= 1 << bi; }
                        let was = (*prev_btns >> bi) & 1;
                        if was != now {
                            h.dev.push(EV_KEY, code, now as i32);
                            changed = true;
                        }
                    }
                }
                if let Some(f) = layout.x {
                    let dx = extract_bits(payload, f);
                    if dx != 0 { h.dev.push(EV_REL, REL_X, dx); changed = true; }
                }
                if let Some(f) = layout.y {
                    let dy = extract_bits(payload, f);
                    if dy != 0 { h.dev.push(EV_REL, REL_Y, dy); changed = true; }
                }
                if let Some(f) = layout.wheel {
                    let w = extract_bits(payload, f);
                    if w != 0 { h.dev.push(EV_REL, REL_WHEEL, w); changed = true; }
                }
                if let Some(f) = layout.hwheel {
                    let hw = extract_bits(payload, f);
                    if hw != 0 { h.dev.push(EV_REL, REL_HWHEEL, hw); changed = true; }
                }
                *prev_btns = btns;
                if changed { h.dev.sync(); }
            }
        }
    }
    
    
    if vt_len > 0 && !grabbed && !crate::fb::fbcon_graphics() {
        crate::tty::console_feed_bytes(&vt_feed[..vt_len]);
    }
}

pub fn attach(
    xhci: &Arc<Xhci>,
    slot: u8,
    port: u8,
    speed: u8,
    vid: u16,
    pid: u16,
    name: String,
    iface_num: u8,
    subclass: u8,
    protocol: u8,
    hid_rlen: u16,
    ep_addr: u8,
    max_pkt: u16,
    interval: u8,
) {
    if protocol == 1 && subclass != 1 {
        
        
        
        return;
    }
    if protocol != 1 && protocol != 2 && (protocol != 0 || hid_rlen == 0) { return }
    let ep_num = ep_addr & 0x0f;
    let dci = ep_num * 2 + 1; 

    
    
    let mouse_layout: Option<MouseLayout> = if protocol == 1 {
        None
    } else {
        let req_len = if hid_rlen > 0 { (hid_rlen as usize).min(1024) } else { 256 };
        let mut rdesc = vec![0u8; req_len];
        let get_rdesc = [
            0x81, 0x06, 0x00, 0x22, iface_num, 0x00,
            req_len as u8, (req_len >> 8) as u8,
        ];
        let parsed = xhci
            .control_xfer(slot, get_rdesc, true, &mut rdesc)
            .ok()
            .and_then(|got| parse_mouse_report_desc(&rdesc[..got]));
        match parsed {
            Some(layout) => {
                if subclass == 1 {
                    
                    let setup_proto = [0x21, 0x0B, 0x01, 0x00, iface_num, 0x00, 0x00, 0x00];
                    let _ = xhci.control_xfer(slot, setup_proto, false, &mut []);
                }
                if let (Some(xf), Some(yf)) = (layout.x, layout.y) {
                    crate::println!(
                        "usb-hid: mouse \"{}\" if={} rid={:?} btns={} x=({},{}b) y=({},{}b) wheel={:?}",
                        name, iface_num, layout.report_id, layout.n_buttons,
                        xf.bit_off, xf.bit_len, yf.bit_off, yf.bit_len,
                        layout.wheel.map(|w| (w.bit_off, w.bit_len))
                    );
                }
                Some(layout)
            }
            None if protocol == 2 => {
                if subclass == 1 {
                    let setup_proto = [0x21, 0x0B, 0x00, 0x00, iface_num, 0x00, 0x00, 0x00];
                    let _ = xhci.control_xfer(slot, setup_proto, false, &mut []);
                }
                Some(MouseLayout::boot())
            }
            None => return,
        }
    };

    if protocol == 1 && subclass == 1 {
        
        let setup_proto = [0x21, 0x0B, 0x00, 0x00, iface_num, 0x00, 0x00, 0x00];
        let _ = xhci.control_xfer(slot, setup_proto, false, &mut []);
    }
    
    let setup_idle = [0x21, 0x0A, 0x00, 0x00, iface_num, 0x00, 0x00, 0x00];
    let _ = xhci.control_xfer(slot, setup_idle, false, &mut []);

    let xfer_len = if let Some(l) = mouse_layout {
        max_pkt.max(l.min_bytes as u16).min(64).max(8)
    } else {
        max_pkt.min(64).max(8)
    };
    if !xhci.configure_endpoint(slot, dci, EP_INTR_IN, max_pkt.max(8), interval, speed) {
        crate::println!("usb-hid: configure_endpoint failed on slot {} ep {:#x}", slot, ep_addr);
        return;
    }

    let id = InputId { bustype: BUS_USB, vendor: vid, product: pid, version: 0x0111 };
    let phys = format!("usb-xhci-port{}/input{}", port, iface_num);
    let mut idev = input::new_device(name, phys, id);
    let kind = if protocol == 1 {
        idev.ev_bits |= 1u64 << EV_KEY;
        for &k in HID_TO_KEY.iter().chain(MOD_KEYS.iter()) {
            if k != 0 { idev.set_key_bit(k); }
        }
        HidKind::Keyboard { prev: [0; 8], caps: false }
    } else {
        let Some(layout) = mouse_layout else { return };
        idev.ev_bits |= (1u64 << EV_KEY) | (1u64 << EV_REL);
        for bi in 0..8usize {
            if let Some((_, code)) = layout.buttons[bi] {
                idev.set_key_bit(code);
            }
        }
        if layout.x.is_some() { idev.rel_bits |= 1u64 << REL_X; }
        if layout.y.is_some() { idev.rel_bits |= 1u64 << REL_Y; }
        if layout.wheel.is_some() { idev.rel_bits |= 1u64 << REL_WHEEL; }
        if layout.hwheel.is_some() { idev.rel_bits |= 1u64 << REL_HWHEEL; }
        HidKind::Mouse { layout, prev_btns: 0 }
    };
    let dev = input::register(idev);
    HIDS.lock().push(HidInst { slot, dci, dev, kind });
    xhci.start_intr_in(slot, dci, xfer_len, on_hid_report);
}



pub fn disconnect(slot: u8) {
    let mut hids = HIDS.lock();
    for h in hids.iter_mut() {
        if h.slot != slot {
            continue;
        }
        if let HidKind::Keyboard { prev, .. } = &mut h.kind {
            let mut changed = false;
            for bit in 0..8 {
                if prev[0] & (1 << bit) != 0 {
                    h.dev.push(EV_KEY, MOD_KEYS[bit], 0);
                    changed = true;
                }
            }
            for &old_k in &prev[2..8] {
                if old_k >= 4 && (old_k as usize) < HID_TO_KEY.len() {
                    let code = HID_TO_KEY[old_k as usize];
                    if code != 0 {
                        h.dev.push(EV_KEY, code, 0);
                        changed = true;
                    }
                }
            }
            *prev = [0; 8];
            if changed {
                h.dev.sync();
            }
        }
    }
    hids.retain(|h| h.slot != slot);
}
