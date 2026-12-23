//! What games ask the BIOS of the Game Boy Advance, as plain native functions: no BIOS file is needed.
use crate::{gba::Gba, music};

/// The interrupt handler, the only part that runs as ARM code: games put their own behind it.
pub const CODE: [(usize, u32); 7] = [(0x18, 0xEA00_0042), (0x128, 0xE92D_500F), (0x12C, 0xE3A0_0301), (0x130, 0xE28F_E000), (0x134, 0xE510_F004), (0x138, 0xE8BD_500F), (0x13C, 0xE25E_F004)];

/// Call `n`, made at the key `at`. The key already is that of the next instruction.
pub extern "win64" fn call(m: &mut Gba, n: u32, at: u32) {
    let [a, b, c, d] = [m.cpu.r[0], m.cpu.r[1], m.cpu.r[2], m.cpu.r[3]];
    m.cpu.cyc += 40;
    m.cpu.bios = 0xE3A0_2004;
    match n {
        0 => {
            let to = if m.mem[crate::gba::IWRAM + 0x7FFA] != 0 { 0x0200_0000 } else { 0x0800_0000 };
            m.fill(crate::gba::IWRAM + 0x7E00, 0x200);
            m.boot();
            m.cpu.key = to;
        }
        1 => {
            for (bit, from, size) in [(0, crate::gba::EWRAM, 0x40000), (1, crate::gba::IWRAM, 0x7E00), (2, crate::gba::PAL, 0x400), (3, crate::gba::VRAM, 0x18000), (4, crate::gba::OAM, 0x400)] { if a >> bit & 1 != 0 { m.fill(from, size); m.cpu.cyc += size as u64 / 2; } }
            let regs = |m: &mut Gba, from: u32, to: u32| for r in (from..to).step_by(2) { m.write(0x0400_0000 | r, 0, 2); };
            if a & 32 != 0 { regs(m, 0x120, 0x12C); regs(m, 0x134, 0x15A); m.write(0x0400_0134, 0x8000, 2); }
            if a & 64 != 0 { regs(m, 0x60, 0x82); m.write(0x0400_0088, 0x200, 2); regs(m, 0x90, 0xA0); }
            if a & 128 != 0 { regs(m, 4, 0x56); regs(m, 0xB0, 0xE0); regs(m, 0x100, 0x110); m.write(0x0400_0200, 0, 2); m.write(0x0400_0202, 0xFFFF, 2); m.write(0x0400_0208, 0, 2); for r in [0x20, 0x26, 0x30, 0x36] { m.write(0x0400_0000 | r, 0x100, 2); } }
            m.write(0x0400_0000, 0x80, 2);
        }
        2 | 3 => { m.cpu.halt = 1; m.cpu.next = 0; }
        4 | 5 => {
            // Interrupt handlers note here what they saw; the call is made again after each until the right one came.
            let (clear, wanted) = if n == 5 { (1, 1) } else { (a, b) };
            const SEEN: u32 = 0x0300_7FF8;
            if m.cpu.waiting == 0 { m.write(0x0400_0208, 1, 2); if clear != 0 { let v = m.read(SEEN, 2); m.write(SEEN, v & !wanted, 2); } }
            let v = m.read(SEEN, 2);
            if v & wanted != 0 { m.write(SEEN, v & !wanted, 2); m.cpu.waiting = 0; return; }
            m.cpu.waiting = wanted | 1 << 16;
            m.cpu.halt = 1;
            m.cpu.next = 0;
            m.cpu.key = at;
        }
        6 | 7 => {
            let (n, d) = if n == 6 { (a as i32, b as i32) } else { (b as i32, a as i32) };
            m.cpu.cyc += 60;
            let (q, r) = if d == 0 { (if n < 0 { -1 } else { 1 }, n) } else { (n.wrapping_div(d), n.wrapping_rem(d)) };
            [m.cpu.r[0], m.cpu.r[1], m.cpu.r[3]] = [q as u32, r as u32, q.unsigned_abs()];
        }
        8 => { m.cpu.r[0] = a.isqrt(); m.cpu.cyc += 150; }
        9 => { m.cpu.r[0] = arctan(a as i32) as u32; m.cpu.cyc += 60; }
        10 => { m.cpu.r[0] = arctan2(a as i16 as i32, b as i16 as i32) as u32 & 0xFFFF; m.cpu.r[3] = 0x170; m.cpu.cyc += 100; }
        11 => {
            let (size, count) = (if c & 1 << 26 != 0 { 4 } else { 2 }, c & 0x1F_FFFF);
            copy(m, a & !(size - 1), b & !(size - 1), count, size, c & 1 << 24 != 0);
            m.cpu.cyc += count as u64 * 4;
        }
        12 => copy(m, a & !3, b & !3, (c & 0x1F_FFFF).next_multiple_of(8), 4, c & 1 << 24 != 0),
        13 => m.cpu.r[0] = 0xBAAE_187F,
        14 => for k in 0..c {
            let (s, d) = (a.wrapping_add(k * 20), b.wrapping_add(k * 16));
            let half = |m: &mut Gba, o: u32| m.read(s + o, 2) as i16 as i32;
            let (cx, cy) = (m.read(s, 4) as i32, m.read(s + 4, 4) as i32);
            let (x, y, sx, sy) = (half(m, 8), half(m, 10), half(m, 12), half(m, 14));
            let [pa, pb, pc, pd] = turn(sx, sy, m.read(s + 16, 2));
            for (o, v) in [pa, pb, pc, pd].into_iter().enumerate() { m.write(d + o as u32 * 2, v as u32, 2); }
            m.write(d + 8, cx.wrapping_sub(pa * x + pb * y) as u32, 4);
            m.write(d + 12, cy.wrapping_sub(pc * x + pd * y) as u32, 4);
        },
        15 => for k in 0..c {
            let s = a.wrapping_add(k * 8);
            let (sx, sy) = (m.read(s, 2) as i16 as i32, m.read(s + 2, 2) as i16 as i32);
            for (o, v) in turn(sx, sy, m.read(s + 4, 2)).into_iter().enumerate() { m.write(b.wrapping_add((k * 4 + o as u32) * d), v as u32, 2); }
        },
        16 => {
            let (len, from, to, more) = (m.read(c, 2), m.read(c + 2, 1), m.read(c + 3, 1), m.read(c + 4, 4));
            if !matches!(from, 1 | 2 | 4 | 8) || to == 0 { return; }
            let (mut word, mut have, mut out) = (0, 0, b);
            for k in 0..len {
                let byte = m.read(a + k, 1);
                for s in (0..8).step_by(from as usize) {
                    let mut v = byte >> s & (1 << from) - 1;
                    if v != 0 || more >> 31 != 0 { v = v.wrapping_add(more & 0x7FFF_FFFF); }
                    word |= v << have;
                    have += to;
                    if have >= 32 { m.write(out, word, 4); out += 4; word = 0; have = 0; }
                }
            }
        }
        0x11 | 0x12 => { let d = lz77(m, a); put(m, b, &d, n == 0x12); }
        0x13 => { let d = huffman(m, a); put(m, b, &d, true); }
        0x14 | 0x15 => {
            let (mut at, mut d) = (a + 4, vec![]);
            let size = (m.read(a, 4) >> 8) as usize;
            while d.len() < size {
                let f = m.read(at, 1); at += 1;
                if f & 128 != 0 { let v = m.read(at, 1) as u8; at += 1; d.resize(d.len() + (f as usize & 127) + 3, v); } else { for _ in 0..=f { d.push(m.read(at, 1) as u8); at += 1; } }
            }
            d.truncate(size);
            put(m, b, &d, n == 0x15);
        }
        0x16..=0x18 => {
            let size = m.read(a, 4) >> 8;
            let mut d = vec![0; size as usize];
            let mut last = 0u32;
            if n == 0x18 { for k in (0..size & !1).step_by(2) { last = last.wrapping_add(m.read(a + 4 + k, 2)); d[k as usize..k as usize + 2].copy_from_slice(&(last as u16).to_le_bytes()); } }
            else { for k in 0..size { last = last.wrapping_add(m.read(a + 4 + k, 1)); d[k as usize] = last as u8; } }
            put(m, b, &d, n != 0x16);
        }
        0x19 => m.write(0x0400_0088, if a != 0 { 0x200 } else { 0 }, 2),
        0x1F => { let f = m.read(a.wrapping_add(4), 4) as f64; m.cpu.r[0] = (f / 2f64.powf((180.0 - b as f64 - c as f64 / 256.0) / 12.0)) as u32; m.cpu.cyc += 100; }
        0x25 => m.cpu.r[0] = 1,
        0x2A => for k in 0..music::COUNT { m.write(a + k * 4, music::AT + k * 8, 4); },
        music::FIRST.. => m.music(n - music::FIRST),
        _ => {}
    }
}

fn copy(m: &mut Gba, from: u32, to: u32, n: u32, size: u32, fill: bool) {
    // The BIOS does not give itself away.
    if from < 0x4000 { return; }
    m.transfer(from, to, n, size, if fill { 0 } else { size as i32 }, size as i32);
}
fn put(m: &mut Gba, to: u32, d: &[u8], halves: bool) {
    // The picture memory takes no single byte.
    if halves { for (k, p) in d.chunks(2).enumerate() { m.write(to + k as u32 * 2, p[0] as u32 | (*p.get(1).unwrap_or(&0) as u32) << 8, 2); } }
    else { for (k, &v) in d.iter().enumerate() { m.write(to + k as u32, v as u32, 1); } }
    m.cpu.cyc += d.len() as u64 * 8;
}
fn lz77(m: &mut Gba, a: u32) -> Vec<u8> {
    let size = (m.read(a, 4) >> 8) as usize;
    let (mut at, mut d) = (a + 4, Vec::with_capacity(size));
    while d.len() < size {
        let flags = m.read(at, 1); at += 1;
        for k in (0..8).rev() {
            if d.len() >= size { break; }
            if flags >> k & 1 == 0 { d.push(m.read(at, 1) as u8); at += 1; continue; }
            let (x, y) = (m.read(at, 1) as usize, m.read(at + 1, 1) as usize); at += 2;
            let back = ((x & 15) << 8 | y) + 1;
            for _ in 0..(x >> 4) + 3 { let v = if back <= d.len() { d[d.len() - back] } else { 0 }; d.push(v); }
        }
    }
    d.truncate(size);
    d
}
fn huffman(m: &mut Gba, a: u32) -> Vec<u8> {
    let head = m.read(a, 4);
    let (bits, size) = (head & 15, (head >> 8) as usize);
    if bits != 4 && bits != 8 { return vec![]; }
    let root = a + 5;
    let mut at = a + 4 + (m.read(a + 4, 1) + 1) * 2;
    let (mut d, mut word, mut have, mut node) = (Vec::with_capacity(size), 0, 0, root);
    while d.len() < size && at < 0x1000_0000 {
        let w = m.read(at, 4); at += 4;
        for k in (0..32).rev() {
            let n = m.read(node, 1);
            let side = w >> k & 1;
            let child = (node & !1) + (n & 63) * 2 + 2 + side;
            if n >> (7 - side) & 1 == 0 { node = child; continue; }
            word |= m.read(child, 1) << have;
            have += bits;
            node = root;
            if have == 32 { d.extend(word.to_le_bytes()); word = 0; have = 0; if d.len() >= size { break; } }
        }
    }
    d.truncate(size);
    d
}

/// Matrix of a rotation with its scales; only the top byte of the angle counts.
fn turn(sx: i32, sy: i32, angle: u32) -> [i32; 4] {
    let t = (angle >> 8 & 255) as f64 * std::f64::consts::TAU / 256.0;
    let (s, c) = ((t.sin() * 16384.0).round() as i32, (t.cos() * 16384.0).round() as i32);
    [sx * c >> 14, -(sx * s >> 14), sy * s >> 14, sy * c >> 14]
}
fn arctan(i: i32) -> i32 {
    let a = -(i.wrapping_mul(i) >> 14);
    let b = [0x390, 0x91C, 0xFB6, 0x16AA, 0x2081, 0x3651, 0xA2F9].iter().fold(0xA9, |b: i32, k| (b.wrapping_mul(a) >> 14) + k);
    i.wrapping_mul(b) >> 16
}
fn arctan2(x: i32, y: i32) -> i32 {
    if y == 0 { return if x >= 0 { 0 } else { 0x8000 }; }
    if x == 0 { return if y >= 0 { 0x4000 } else { 0xC000 }; }
    let (flat, steep) = (|| arctan((y << 14) / x), || arctan((x << 14) / y));
    match (x >= 0, y >= 0) {
        (true, true) if x >= y => flat(), (false, true) if -x >= y => flat() + 0x8000, (_, true) => 0x4000 - steep(),
        (false, false) if -x > -y => flat() + 0x8000, (true, false) if x >= -y => flat() + 0x10000, _ => 0xC000 - steep(),
    }
}

#[test]
fn angles() {
    assert_eq!([arctan2(100, 0), arctan2(0, 100), arctan2(-100, 0), arctan2(0, -100)], [0, 0x4000, 0x8000, 0xC000]);
    for (x, y, want) in [(100, 100, 0x2000), (-100, 100, 0x6000), (-100, -100, 0xA000), (100, -100, 0xE000)] { assert!((arctan2(x, y) - want).abs() < 8, "{x} {y} {:x}", arctan2(x, y)); }
    assert_eq!(turn(256, 256, 0), [256, 0, 0, 256]);
}
