//! PNG pictures of the achievements. They come from a server: anything odd gives `None`, never a crash.
use crate::zip::inflate;

/// Width, height, and colours; what is clear shows black.
pub fn read(d: &[u8]) -> Option<(usize, usize, Vec<u32>)> {
    let mut d = d.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
    let (mut head, mut colors, mut clear, mut packed): (&[u8], &[u8], &[u8], _) = (&[], &[], &[], vec![]);
    while d.len() >= 12 {
        let n = u32::from_be_bytes(d[..4].try_into().ok()?) as usize;
        let body = d.get(8..n.checked_add(8)?)?;
        match &d[4..8] { b"IHDR" => head = body, b"PLTE" => colors = body, b"tRNS" => clear = body, b"IDAT" => packed.extend(body), b"IEND" => break, _ => {} }
        d = d.get(n + 12..)?;
    }
    let size = |k: usize| Some(u32::from_be_bytes(head.get(k..k + 4)?.try_into().ok()?) as usize);
    let (w, h) = (size(0)?, size(4)?);
    let &[bits, kind, _, _, 0] = head.get(8..13)? else { return None };
    let parts = match kind { 0 | 3 => 1, 2 => 3, 4 => 2, 6 => 4, _ => return None };
    if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) || !matches!(bits, 1 | 2 | 4 | 8) || bits < 8 && parts > 1 { return None; }
    let line = (w * parts * bits as usize).div_ceil(8);
    let mut raw = inflate(packed.get(2..)?, (line + 1) * h)?;
    let mut out = Vec::with_capacity(w * h);
    let mut above = vec![0; line];
    for row in raw.chunks_exact_mut(line + 1) {
        let (how, row) = row.split_first_mut()?;
        for i in 0..line {
            let a = if i < parts { 0 } else { row[i - parts] } as i32;
            let (b, c) = (above[i] as i32, if i < parts { 0 } else { above[i - parts] } as i32);
            let guess = match how {
                0 => 0, 1 => a, 2 => b, 3 => (a + b) / 2,
                4 => { let (p, q, r) = ((b - c).abs(), (a - c).abs(), (a + b - 2 * c).abs()); if p <= q && p <= r { a } else if q <= r { b } else { c } }
                _ => return None,
            };
            row[i] = row[i].wrapping_add(guess as u8);
        }
        above.copy_from_slice(row);
        for x in 0..w {
            let at = |k: usize| row[x * parts + k] as u32;
            let v = if bits == 8 { at(0) } else { let k = x * bits as usize; (row[k / 8] >> (8 - bits as usize - k % 8)) as u32 & ((1 << bits) - 1) };
            let (rgb, a) = match kind {
                0 => ([v * 255 / ((1 << bits) - 1); 3], 255),
                2 => ([v, at(1), at(2)], 255),
                3 => { let c = colors.get(v as usize * 3..v as usize * 3 + 3)?; ([c[0] as u32, c[1] as u32, c[2] as u32], clear.get(v as usize).map_or(255, |&a| a as u32)) }
                4 => ([v; 3], at(1)),
                _ => ([v, at(1), at(2)], at(3)),
            };
            out.push(rgb.iter().fold(0, |s, c| s << 8 | c * a / 255));
        }
    }
    Some((w, h, out))
}

#[test]
fn pictures_are_read() {
    // Two dots, red then half clear green, not packed.
    let raw = [0, 255, 0, 0, 255, 0, 255, 0, 128];
    let z = [&[0x78, 1, 1, 9, 0, 0xF6, 0xFF][..], &raw, &[0; 4]].concat();
    let mut d = b"\x89PNG\r\n\x1a\n".to_vec();
    for (name, body) in [(b"IHDR", vec![0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0]), (b"IDAT", z), (b"IEND", vec![])] { d.extend((body.len() as u32).to_be_bytes()); d.extend(name); d.extend(body); d.extend([0; 4]); }
    assert_eq!(read(&d), Some((2, 1, vec![0xFF0000, 0x008000])));
    for n in 0..d.len() - 12 { assert_eq!(read(&d[..n]), None); }
}
