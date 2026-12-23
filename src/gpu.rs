//! The picture of the Game Boy Advance, one line at a time.
//! A dot is `colour | OPAQUE | layer << 16`. Layers are laid from the farthest to the nearest, keeping the last two dots.

/// The same loop twice, the second time for processors that take eight dots at once: the choice is made when it runs.
macro_rules! wide { ($(#[$m:meta])* $v:vis fn $name:ident($($a:ident: $t:ty),* $(,)?) $body:block) => {
    $(#[$m])*
    #[inline]
    $v fn $name($($a: $t),*) {
        #[inline(always)]
        fn any($($a: $t),*) $body
        #[target_feature(enable = "avx2")]
        unsafe fn eight($($a: $t),*) { any($($a),*) }
        if std::is_x86_feature_detected!("avx2") { unsafe { eight($($a),*) } } else { any($($a),*) }
    }
} }
pub(crate) use wide;

pub const W: usize = 240;
pub const H: usize = 160;
/// Finest picture: four times as many dots each way, where something turns or grows.
pub const FINE: usize = 4;
const OPAQUE: u32 = 0x8000;
const SEMI: u32 = 1 << 22;
/// Priority of a sprite.
const DEPTH: u32 = 24;
type Line = [u32; W * FINE];

/// The finished picture. Line `y` starts at `y * FINE * W * FINE`; `scale` tells how many dots and rows it holds.
pub struct Screen { pub dots: Vec<u32>, pub scale: [(u8, u8); H], pub fine: u8, pub skip: bool, pub colors: Box<[u32; 32768]> }
impl Screen {
    pub fn new() -> Screen { let mut s = Screen { dots: vec![0; W * FINE * H * FINE], scale: [(1, 1); H], fine: 1, skip: false, colors: vec![0; 32768].try_into().unwrap() }; s.tint(0); s }
    /// 0: colours as games send them; 1: as the screen of the console showed them.
    pub fn tint(&mut self, kind: u8) { for (c, o) in self.colors.iter_mut().enumerate() { *o = color(c as u32, kind); } }
    pub fn source(&self) -> crate::filter::Source<'_> { crate::filter::Source { dots: &self.dots, stride: W * FINE * FINE, sub: W * FINE, left: 0, w: W, h: H, scale: &self.scale } }
}
pub fn color(c: u32, kind: u8) -> u32 {
    let [r, g, b] = [c & 31, c >> 5 & 31, c >> 10 & 31];
    if kind == 0 { return [r, g, b].iter().fold(0, |s, v| s << 8 | v << 3 | v >> 2); }
    // The Color mixes its colours too, but stays light.
    if kind == 2 { return [r * 26 + g * 4 + b * 2, g * 24 + b * 8, r * 6 + g * 4 + b * 22].iter().fold(0, |s, v| s << 8 | (v.min(&960) >> 2) * 255 / 240); }
    // Light leaks from one colour to its neighbours, and the screen is darker than ours.
    let [r, g, b] = [r, g, b].map(|v| (v as f32 / 31.0).powf(1.5));
    [r * 0.82 + g * 0.18, r * 0.1 + g * 0.68 + b * 0.22, r * 0.12 + g * 0.17 + b * 0.71].iter().fold(0, |s, v| s << 8 | (v.powf(1.0 / 2.0) * 255.0) as u32)
}

/// Where the two turning layers are, line after line.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Turning { pub at: [[i32; 2]; 2], last: [[i32; 4]; 2], known: [u32; 2] }

pub struct Memory<'a> { pub vram: &'a [u8], pub pal: &'a [u8], pub oam: &'a [u8], pub io: &'a [u16] }
fn half(m: &[u8], at: usize) -> u32 { m[at] as u32 | (m[at + 1] as u32) << 8 }
impl Memory<'_> {
    fn ink(&self, n: usize) -> u32 { half(self.pal, n * 2 & 0x3FE) & 0x7FFF | OPAQUE }

    fn plain(&self, n: usize, y: usize, out: &mut [u32]) {
        let c = self.io[4 + n] as usize;
        let (sx, sy) = (self.io[8 + n * 2] as usize & 511, self.io[9 + n * 2] as usize & 511);
        let (tiles, map) = ((c >> 2 & 3) << 14, (c >> 8 & 31) << 11);
        let y = if c & 64 != 0 { y - y % ((self.io[0x26] as usize >> 4 & 15) + 1) } else { y } + sy;
        let (big_x, big_y, deep) = (c >> 14 & 1, c >> 15, c & 128 != 0);
        let row = map + if big_y != 0 && y & 256 != 0 { if big_x != 0 { 0x1000 } else { 0x800 } } else { 0 } + (y >> 3 & 31) * 64;
        let mut pal = [0; 256];
        let mut last = usize::MAX;
        if deep { for (k, p) in pal.iter_mut().enumerate() { *p = self.ink(k); } pal[0] = 0; }
        let mut x = 0;
        while x < W {
            let at = x + sx;
            let e = half(self.vram, (row + if big_x != 0 && at & 256 != 0 { 0x800 } else { 0 } + (at >> 3 & 31) * 2) & 0xFFFF) as usize;
            let line = if e & 0x800 != 0 { 7 - (y & 7) } else { y & 7 };
            let skip = at & 7;
            let n = (8 - skip).min(W - x);
            let flip = if e & 0x400 != 0 { 7 } else { 0 };
            if deep {
                let from = tiles + (e & 0x3FF) * 64 + line * 8;
                // Tiles cannot come from the memory of the sprites.
                if from < 0x10000 { for k in 0..n { out[x + k] = pal[self.vram[from + (skip + k ^ flip)] as usize]; } } else { out[x..x + n].fill(0); }
            } else {
                let from = tiles + (e & 0x3FF) * 32 + line * 4;
                let bits = if from < 0x10000 { u32::from_le_bytes(self.vram[from..from + 4].try_into().unwrap()) } else { 0 };
                if bits == 0 { out[x..x + n].fill(0); } else {
                    let p = e >> 12;
                    if p != last { last = p; for k in 1..16 { pal[k] = self.ink(p * 16 + k); } pal[0] = 0; }
                    for k in 0..n { out[x + k] = pal[(bits >> ((skip + k ^ flip) * 4) & 15) as usize]; }
                }
            }
            x += n;
        }
    }

    /// A layer that turns, or a picture dot by dot. `sub` out of `fine` rows of this line.
    #[allow(clippy::too_many_arguments)]
    fn turning(&self, n: usize, mode: usize, t: &Turning, slope: [i32; 4], sub: i32, fine: i32, y: usize, out: &mut [u32]) {
        let c = self.io[4 + n] as usize;
        let k = n - 2;
        let r = 0x10 + k * 8;
        let shift = 8 + fine.trailing_zeros();
        let (pa, pc) = (self.io[r] as i16 as i32 + slope[2] * sub / fine, self.io[r + 2] as i16 as i32 + slope[3] * sub / fine);
        let back = if c & 64 != 0 { (y % ((self.io[0x26] as usize >> 4 & 15) + 1)) as i32 } else { 0 };
        let mut x = (t.at[k][0] - back * self.io[r + 1] as i16 as i32) * fine + slope[0] * sub;
        let mut yy = (t.at[k][1] - back * self.io[r + 3] as i16 as i32) * fine + slope[1] * sub;
        let width = W * fine as usize;
        if mode < 3 {
            let (size, tiles, map, wraps) = (128i32 << (c >> 14), (c >> 2 & 3) << 14, (c >> 8 & 31) << 11, c & 0x2000 != 0);
            let row = size as usize >> 3;
            let mut pal = [0; 256];
            for (k, p) in pal.iter_mut().enumerate().skip(1) { *p = self.ink(k); }
            for o in &mut out[..width] {
                let (mut px, mut py) = (x >> shift, yy >> shift);
                x += pa; yy += pc;
                if (px | py) & !(size - 1) != 0 { if !wraps { *o = 0; continue; } px &= size - 1; py &= size - 1; }
                let (px, py) = (px as usize, py as usize);
                let t = self.vram[map + (py >> 3) * row + (px >> 3) & 0xFFFF] as usize;
                *o = pal[self.vram[tiles + t * 64 + (py & 7) * 8 + (px & 7) & 0xFFFF] as usize];
            }
            return;
        }
        let (w, h) = if mode == 5 { (160, 128) } else { (240, 160) };
        let page = if mode != 3 && self.io[0] & 16 != 0 { 0xA000 } else { 0 };
        for o in &mut out[..width] {
            let (px, py) = (x >> shift, yy >> shift);
            x += pa; yy += pc;
            if px < 0 || py < 0 || px >= w || py >= h { *o = 0; continue; }
            let at = (py * w + px) as usize;
            *o = if mode == 4 { let v = self.vram[page + at] as usize; if v == 0 { 0 } else { self.ink(v) } } else { half(self.vram, page + at * 2) & 0x7FFF | OPAQUE };
        }
    }

    /// Sprites of line `y`: the dots, and where they open the window. Returns which priorities are there.
    fn sprites(&self, y: usize, sub: i32, fine: usize, out: &mut Line, hole: &mut [u8]) -> u8 {
        let control = self.io[0] as usize;
        let (mut seen, one) = (0, control & 64 != 0);
        let mosaic = self.io[0x26] as usize;
        let mut inks = [0; 256];
        let mut last = usize::MAX;
        for s in 0..128 {
            let (a, b, c) = (half(self.oam, s * 8) as usize, half(self.oam, s * 8 + 2) as usize, half(self.oam, s * 8 + 4) as usize);
            let turns = a & 0x100 != 0;
            if !turns && a & 0x200 != 0 { continue; }
            let (w, h) = match (a >> 14, b >> 14) { (0, k) => (8 << k, 8 << k), (1, k) => ([16, 32, 32, 64][k], [8, 8, 16, 32][k]), (2, k) => ([8, 8, 16, 32][k], [16, 32, 32, 64][k]), _ => continue };
            let double = turns && a & 0x200 != 0;
            let (bw, bh) = if double { (w * 2, h * 2) } else { (w, h) };
            let mut line = y.wrapping_sub(a & 255) & 255;
            if line >= bh { continue; }
            let kind = a >> 10 & 3;
            if kind == 3 { continue; }
            let mut left = b as i32 & 511;
            if left >= 256 { left -= 512; }
            let tile = c & 1023;
            if control & 7 > 2 && tile < 512 { continue; }
            let deep = a & 0x2000 != 0;
            let depth = c as u32 >> 10 & 3;
            let mut mx = 1;
            if a & 0x1000 != 0 { mx = (mosaic >> 8 & 15) + 1; line = line.saturating_sub(y % ((mosaic >> 12) + 1)); }
            let bank = if deep { 256 } else { 16 + (c >> 12) };
            if bank != last { last = bank; let from = if deep { 256 } else { bank * 16 }; for k in 1..if deep { 256 } else { 16 } { inks[k] = self.ink(from + k) | 16 << 16; } }
            let stride = if one { w * if deep { 8 } else { 4 } } else { 1024 };
            let extra = depth << DEPTH | if kind == 1 { SEMI } else { 0 };
            let dot = |px: usize, py: usize| -> usize {
                if deep { let from = tile * 32 + (py >> 3) * stride + (px >> 3) * 64 + (py & 7) * 8 + (px & 7); self.vram[0x10000 + (from & 0x7FFF)] as usize }
                else { let from = tile * 32 + (py >> 3) * stride + (px >> 3) * 32 + (py & 7) * 4 + (px >> 1 & 3); (self.vram[0x10000 + (from & 0x7FFF)] >> ((px & 1) * 4)) as usize & 15 }
            };
            let mut put = |x: usize, v: usize| {
                if v == 0 { return; }
                if kind == 2 { hole[x] = 1; return; }
                if out[x] == 0 || depth < out[x] >> DEPTH & 3 { out[x] = inks[v] | extra; seen |= 1 << depth; }
            };
            let from = (-left).max(0);
            let to = (W as i32 - left).min(bw as i32);
            if !turns {
                let py = if b & 0x2000 != 0 { h - 1 - line } else { line };
                for i in from..to {
                    let x = (left + i) as usize;
                    let i = if mx > 1 { (i as usize).saturating_sub(x % mx) } else { i as usize };
                    let v = dot(if b & 0x1000 != 0 { w - 1 - i } else { i }, py);
                    if v != 0 { for f in 0..fine { put(x * fine + f, v); } }
                }
                continue;
            }
            let p = |k: usize| half(self.oam, (b >> 9 & 31) * 32 + 6 + k * 8) as i16 as i32;
            let (pa, pb, pc, pd) = (p(0), p(1), p(2), p(3));
            let f = fine as i32;
            // From the middle of the sprite, in dots of the fine picture.
            let (cx, cy) = (bw as i32 / 2, bh as i32 / 2);
            let dy = (line as i32 - cy) * f + sub;
            let shift = 8 + f.trailing_zeros();
            for i in from.max(0) * f..to * f {
                let i = if mx > 1 { i - (left * f + i) % (mx as i32 * f) } else { i };
                let dx = i - cx * f;
                let (px, py) = ((pa * dx + pb * dy >> shift) + w as i32 / 2, (pc * dx + pd * dy >> shift) + h as i32 / 2);
                if (px as usize) < w && (py as usize) < h { let x = left * f + i; if x >= 0 { put(x as usize, dot(px as usize, py as usize)); } }
            }
        }
        seen
    }
    /// Does a sprite that really turns or grows touch this line?
    fn turned(&self, y: usize) -> bool {
        (0..128).any(|s| {
            let (a, b) = (half(self.oam, s * 8) as usize, half(self.oam, s * 8 + 2) as usize);
            if a & 0x100 == 0 || a >> 14 == 3 { return false; }
            let h = [[8, 16, 32, 64], [8, 8, 16, 32], [16, 32, 32, 64]][a >> 14][b >> 14] << (a >> 9 & 1);
            if y.wrapping_sub(a & 255) & 255 >= h { return false; }
            let p = |k: usize| half(self.oam, (b >> 9 & 31) * 32 + 6 + k * 8) as i16;
            [p(0), p(1), p(2), p(3)] != [256, 0, 0, 256]
        })
    }
}

wide! { fn over(top: &mut [u32], under: &mut [u32], new: &[u32], tag: u32) { for ((t, u), &n) in top.iter_mut().zip(under).zip(new) { let m = if n & OPAQUE != 0 { !0 } else { 0u32 }; *u = *t & m | *u & !m; *t = (n | tag) & m | *t & !m; } } }
wide! { fn over_part(top: &mut [u32], under: &mut [u32], new: &[u32], tag: u32, open: &[u8], bit: u8) { for (((t, u), &n), &w) in top.iter_mut().zip(under).zip(new).zip(open) { let m = if n & OPAQUE != 0 && w & bit != 0 { !0 } else { 0u32 }; *u = *t & m | *u & !m; *t = (n | tag) & m | *t & !m; } } }
wide! { fn over_sprites(top: &mut [u32], under: &mut [u32], new: &[u32], depth: u32, open: &[u8]) { for (((t, u), &n), &w) in top.iter_mut().zip(under).zip(new).zip(open) { let m = if n & OPAQUE != 0 && n >> DEPTH == depth && w & 16 != 0 { !0 } else { 0u32 }; *u = *t & m | *u & !m; *t = n & m | *t & !m; } } }

/// Two colours, each with its weight out of 16.
fn mix(a: u32, b: u32, ka: u32, kb: u32) -> u32 {
    let one = |s: u32| ((a >> s & 31) * ka + (b >> s & 31) * kb >> 4).min(31) << s;
    one(0) | one(5) | one(10)
}

pub fn line(m: &Memory, t: &mut Turning, y: usize, s: &mut Screen) {
    let io = m.io;
    let control = io[0];
    let mode = control as usize & 7;
    let start = y * FINE * W * FINE;
    // Slope from the previous line: the same as the registers say, unless the game moves the layer itself on each line.
    let mut slopes = [[0; 4]; 2];
    for k in 0..2 {
        let r = 0x10 + k * 8;
        let now = [t.at[k][0], t.at[k][1], io[r] as i16 as i32, io[r + 2] as i16 as i32];
        let own = [io[r + 1] as i16 as i32, io[r + 3] as i16 as i32, 0, 0];
        let d: [i32; 4] = std::array::from_fn(|i| now[i] - t.last[k][i]);
        slopes[k] = if t.known[k] != 0 && d[0].abs() < 64 << 8 && d[1].abs() < 64 << 8 && d[2].abs() < 256 && d[3].abs() < 256 { d } else { own };
        (t.last[k], t.known[k]) = (now, (y < H - 1) as u32);
    }
    if s.skip { return; }
    s.scale[y] = (1, 1);
    if control & 0x80 != 0 { s.dots[start..start + W].fill(s.colors[0x7FFF]); return; }
    let shown: Vec<usize> = (0..4).rev().filter(|&n| control >> (8 + n) & 1 != 0 && match mode { 0 => true, 1 => n < 3, 2 => n > 1, _ => n == 2 && mode < 6 }).collect();
    let turns = |n: usize| mode > 0 && n > 1;
    let still = |k: usize| { let r = 0x10 + k * 8; [io[r], io[r + 1], io[r + 2], io[r + 3]] == [256, 0, 0, 256] };
    let fine = if s.fine > 1 && (shown.iter().any(|&n| turns(n) && !still(n - 2)) || control & 0x1000 != 0 && m.turned(y)) { s.fine as usize } else { 1 };
    s.scale[y] = (fine as u8, fine as u8);
    let w = W * fine;

    let mut layers = [[0; W * FINE]; 4];
    for &n in &shown {
        if turns(n) { continue; }
        m.plain(n, y, &mut layers[n]);
        if fine > 1 { for x in (0..W).rev() { let c = layers[n][x]; layers[n][x * fine..(x + 1) * fine].fill(c); } }
    }
    let windows = control >> 13;
    for sub in 0..fine {
        for &n in &shown { if turns(n) { m.turning(n, mode, t, slopes[n - 2], sub as i32, fine as i32, y, &mut layers[n]); } }
        let mx = (io[0x26] as usize & 15) + 1;
        if mx > 1 { for &n in &shown { if io[4 + n] & 64 != 0 && (turns(n) || sub == 0) { for x in 0..w { layers[n][x] = layers[n][x - x % (mx * fine)]; } } } }
        let mut sprites = [0; W * FINE];
        let mut hole = [0; W * FINE];
        let seen = if control & 0x1000 != 0 { m.sprites(y, sub as i32, fine, &mut sprites, &mut hole) } else { 0 };
        let mut open = [0x3F; W * FINE];
        if windows != 0 {
            let (inside, outside) = (io[0x24], io[0x25]);
            open[..w].fill(outside as u8 & 0x3F);
            if windows & 4 != 0 { for (o, &h) in open.iter_mut().zip(&hole) { if h != 0 { *o = (outside >> 8) as u8 & 0x3F; } } }
            for k in [1, 0] {
                if windows >> k & 1 == 0 { continue; }
                let (h, v) = (io[0x20 + k] as usize, io[0x22 + k] as usize);
                let (top, bottom, left, right) = (v >> 8, v & 255, h >> 8, h & 255);
                if !(if top <= bottom { (top..bottom).contains(&y) } else { y >= top || y < bottom }) { continue; }
                let v = (inside >> (k * 8)) as u8 & 0x3F;
                if left <= right { open[left.min(W) * fine..right.min(W) * fine].fill(v); } else { open[left.min(W) * fine..w].fill(v); open[..right.min(W) * fine].fill(v); }
            }
        }
        let (mut top, mut under) = ([m.ink(0) | 32 << 16; W * FINE], [0; W * FINE]);
        for depth in (0..4).rev() {
            for &n in &shown {
                if io[4 + n] & 3 != depth { continue; }
                if windows != 0 { over_part(&mut top[..w], &mut under[..w], &layers[n][..w], 1 << (16 + n), &open[..w], 1 << n); } else { over(&mut top[..w], &mut under[..w], &layers[n][..w], 1 << (16 + n)); }
            }
            if seen >> depth & 1 != 0 { over_sprites(&mut top[..w], &mut under[..w], &sprites[..w], depth as u32, &open[..w]); }
        }
        let blend = io[0x28] as u32;
        let (effect, one, two) = (blend >> 6 & 3, blend & 63, blend >> 8 & 63);
        let to = &mut s.dots[start + sub * W * FINE..][..w];
        if effect == 0 && seen == 0 { for (o, &c) in to.iter_mut().zip(&top) { *o = s.colors[c as usize & 0x7FFF]; } continue; }
        let (ka, kb, ky) = ((io[0x29] as u32 & 31).min(16), (io[0x29] as u32 >> 8 & 31).min(16), (io[0x2A] as u32 & 31).min(16));
        for (x, o) in to.iter_mut().enumerate() {
            let (c, below) = (top[x], under[x]);
            let mut v = c & 0x7FFF;
            if c & SEMI != 0 && below >> 16 & two != 0 { v = mix(v, below, ka, kb); }
            else if effect != 0 && c >> 16 & one != 0 && open[x] & 32 != 0 {
                match effect { 1 => if below >> 16 & two != 0 { v = mix(v, below, ka, kb); }, 2 => v = mix(v, 0x7FFF, 16 - ky, ky), _ => v = mix(v, 0, 16 - ky, 0) }
            }
            *o = s.colors[v as usize];
        }
    }
}
