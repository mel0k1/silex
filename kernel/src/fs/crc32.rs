


#![deny(unsafe_code)]

pub const CRC32_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u32;
        let mut j = 0;
        while j < 8 {
            c = if (c & 1) != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            j += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

#[inline]
pub fn crc32_update(crc: u32, data: &[u8]) -> u32 {
    let mut c = !crc;
    for &b in data {
        c = CRC32_TABLE[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}




pub fn parse_gzip_header(s: &[u8]) -> Option<usize> {
    if s.len() < 10 || s[0] != 0x1f || s[1] != 0x8b || s[2] != 8 {
        return None;
    }
    let flg = s[3];
    if flg & 0xe0 != 0 { return None } 
    let mut o = 10usize;
    if flg & 0x04 != 0 { 
        if o + 2 > s.len() { return None }
        let xlen = u16::from_le_bytes([s[o], s[o + 1]]) as usize;
        o = o.checked_add(2)?.checked_add(xlen)?;
        if o > s.len() { return None }
    }
    if flg & 0x08 != 0 { 
        let nul = s.get(o..)?.iter().position(|&b| b == 0)?;
        o += nul + 1;
    }
    if flg & 0x10 != 0 { 
        let nul = s.get(o..)?.iter().position(|&b| b == 0)?;
        o += nul + 1;
    }
    if flg & 0x02 != 0 { 
        if o + 2 > s.len() { return None }
        let want_hcrc = u16::from_le_bytes([s[o], s[o + 1]]);
        let got_hcrc = (crc32_update(0, &s[..o]) & 0xffff) as u16;
        if want_hcrc != got_hcrc { return None }
        o += 2;
    }
    if o > s.len() { return None }
    Some(o)
}
