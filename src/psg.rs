//! The four voices all three consoles share. Time is counted in clocks of the first Game Boy, 4194304 a second.
//! Each sample is the mean of what the voices did meanwhile, not a glimpse of it: high notes stay clean.

/// Samples per second, and clocks for each.
pub const RATE: u32 = 65536;
const SAMPLE: u32 = 64;
/// Most samples in a picture.
pub const ROOM: usize = 2048;
const STEP: u32 = 8192;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Voice {
    on: u8, volume: u8, place: u8, tick: u8,
    len: u16, freq: u16,
    /// Clocks before the next move, and between two.
    timer: u32, period: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Psg {
    at: u64, sum: [u32; 2], into: u32, until: u32,
    v: [Voice; 4],
    /// Registers FF10 to FF2F as written, then the waves: two banks on the Advance.
    regs: [u8; 32], pub wave: [[u8; 16]; 2],
    step: u8, sweep: u8, sweeping: u8, pub on: u8, noise: u16, pub advance: u8, pub color: u8,
    /// The sweep works on its own copy of the note, and remembers whether it went down.
    shadow: u16, down: u8,
}
const DUTY: [u8; 4] = [0b1000_0000, 0b1000_0001, 0b1110_0001, 0b0111_1110];
/// Bits that always read 1.
const MASK: [u8; 32] = [0x80, 0x3F, 0, 0xFF, 0xBF, 0xFF, 0x3F, 0, 0xFF, 0xBF, 0x7F, 0xFF, 0x9F, 0xFF, 0xBF, 0xFF, 0xFF, 0, 0, 0xBF, 0, 0, 0x70, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];

impl Psg {
    pub fn new(advance: bool) -> Psg {
        let mut p = Psg { at: 0, sum: [0; 2], into: 0, until: STEP, v: [Voice { timer: 64, period: 64, ..Voice::default() }; 4], regs: [0; 32], wave: [[0; 16]; 2], step: 0, sweep: 0, sweeping: 0, on: 1, noise: 0x7FFF, advance: advance as u8, color: 0, shadow: 0, down: 0 };
        if !advance { for (r, v) in [(1, 0x80), (2, 0xF3), (0x14, 0x77), (0x15, 0xF3)] { p.regs[r] = v; } }
        p
    }
    fn dac(&self, k: usize) -> bool { if k == 2 { self.regs[0x0A] & 0x80 != 0 } else { self.regs[[2, 7, 0, 0x11][k]] & 0xF8 != 0 } }
    fn level(&self, k: usize) -> u32 {
        let v = &self.v[k];
        if v.on == 0 { return 0; }
        (match k {
            0 | 1 => v.volume * (DUTY[self.regs[k * 5 + 1] as usize >> 6] >> v.place & 1),
            2 => {
                let two = self.advance != 0 && self.regs[0x0A] & 0x20 != 0;
                let bank = if self.advance == 0 { 0 } else { (self.regs[0x0A] >> 6 & 1) as usize ^ (two && v.place >= 32) as usize };
                let b = self.wave[bank][v.place as usize >> 1 & 15];
                let s = if v.place & 1 == 0 { b >> 4 } else { b & 15 };
                if self.advance != 0 && self.regs[0x0C] & 0x80 != 0 { s * 3 / 4 } else { match self.regs[0x0C] >> 5 & 3 { 0 => 0, n => s >> (n - 1) } }
            }
            _ => v.volume * (!self.noise & 1) as u8,
        }) as u32
    }
    /// Sum of the level of voice `k` over `n` clocks.
    fn span(&mut self, k: usize, n: u32) -> u32 {
        if self.v[k].on == 0 { return 0; }
        let (mut left, mut sum) = (n, 0);
        let mut now = self.level(k);
        while self.v[k].timer <= left {
            let v = &mut self.v[k];
            sum += now * v.timer;
            left -= v.timer;
            v.timer = v.period.max(2);
            match k {
                0 | 1 => v.place = v.place + 1 & 7,
                2 => v.place = v.place + 1 & if self.advance != 0 && self.regs[0x0A] & 0x20 != 0 { 63 } else { 31 },
                _ => {
                    let bit = (self.noise ^ self.noise >> 1) & 1;
                    self.noise = self.noise >> 1 | bit << 14;
                    if self.regs[0x12] & 8 != 0 { self.noise = self.noise & !0x40 | bit << 6; }
                }
            }
            now = self.level(k);
        }
        self.v[k].timer -= left;
        sum + now * left
    }
    /// Goes on to clock `to`; `out` gets each sample, from 0 to 480 times `SAMPLE`, left then right.
    pub fn run(&mut self, to: u64, mut out: impl FnMut([u32; 2])) {
        while self.at < to {
            // Turned on again, the beat no longer falls between two samples.
            let n = ((SAMPLE - self.into).min(self.until) as u64).min(to - self.at) as u32;
            if self.on != 0 {
                let pan = self.regs[0x15];
                let mut side = [0; 2];
                for k in 0..4 { let s = self.span(k, n); if pan >> k & 0x10 != 0 { side[0] += s; } if pan >> k & 1 != 0 { side[1] += s; } }
                let vol = self.regs[0x14] as u32;
                self.sum[0] += side[0] * ((vol >> 4 & 7) + 1);
                self.sum[1] += side[1] * ((vol & 7) + 1);
            }
            self.at += n as u64;
            self.into += n;
            self.until -= n;
            if self.into == SAMPLE { self.into = 0; out(std::mem::take(&mut self.sum)); }
            if self.until == 0 { self.until = STEP; self.beat(); }
        }
    }
    pub fn time(&self) -> u64 { self.at }

    fn beat(&mut self) {
        if self.on == 0 { return; }
        if self.step & 1 == 0 { for k in 0..4 { if self.regs[k * 5 + 4] & 0x40 != 0 { self.shorten(k); } } }
        if self.step & 3 == 2 && self.sweeping != 0 {
            self.sweep = self.sweep.saturating_sub(1);
            if self.sweep == 0 {
                let r = self.regs[0];
                self.sweep = if r >> 4 & 7 == 0 { 8 } else { r >> 4 & 7 };
                if r >> 4 & 7 != 0 { let f = self.swept(); if f < 2048 && r & 7 != 0 { self.shadow = f; self.v[0].freq = f; self.v[0].period = (2048 - f as u32) * 4; self.regs[3] = f as u8; self.regs[4] = self.regs[4] & !7 | (f >> 8) as u8; self.swept(); } }
            }
        }
        if self.step == 7 {
            for k in [0, 1, 3] {
                let r = self.regs[k * 5 + 2];
                let v = &mut self.v[k];
                if r & 7 == 0 || v.on == 0 { continue; }
                v.tick = v.tick.saturating_sub(1);
                if v.tick == 0 { v.tick = r & 7; if r & 8 != 0 { v.volume = (v.volume + 1).min(15); } else { v.volume = v.volume.saturating_sub(1); } }
            }
        }
        self.step = self.step + 1 & 7;
    }
    fn shorten(&mut self, k: usize) { let v = &mut self.v[k]; if v.len > 0 { v.len -= 1; if v.len == 0 { v.on = 0; } } }
    fn swept(&mut self) -> u16 {
        let (f, r) = (self.shadow, self.regs[0]);
        self.down |= r & 8;
        let d = f >> (r & 7);
        let f = if r & 8 != 0 { f.wrapping_sub(d) } else { f + d };
        if f > 2047 && r & 8 == 0 { self.v[0].on = 0; }
        f
    }

    /// Register FF10 + `r`, up to the waves.
    pub fn read(&self, r: usize) -> u8 {
        match r {
            0x16 => self.on << 7 | 0x70 | (0..4).fold(0, |s, k| s | self.v[k].on << k),
            0x20..=0x2F => match self.wave_at(r - 0x20) { Some(k) => self.wave[self.hidden()][k], None => 0xFF },
            _ => self.regs[r] | MASK[r],
        }
    }
    /// The bank of waves that is not played can be written.
    fn hidden(&self) -> usize { if self.advance != 0 { (!self.regs[0x0A] >> 6 & 1) as usize } else { 0 } }
    /// While the wave plays, the Color only reaches the byte being played, and the first model next to nothing.
    fn wave_at(&self, k: usize) -> Option<usize> { if self.advance != 0 || self.v[2].on == 0 { Some(k) } else if self.color != 0 { Some(self.v[2].place as usize >> 1 & 15) } else { None } }
    pub fn write(&mut self, r: usize, x: u8) {
        if r >= 0x20 { let b = self.hidden(); if let Some(k) = self.wave_at(r - 0x20) { self.wave[b][k] = x; } return; }
        if r == 0x16 {
            let on = x >> 7;
            if on < self.on { self.regs = [0; 32]; for v in &mut self.v { *v = Voice { timer: 64, period: 64, len: if self.advance | self.color == 0 { v.len } else { 0 }, ..Voice::default() }; } self.sweeping = 0; }
            if on > self.on { self.step = 0; self.until = STEP; }
            self.on = on;
            return;
        }
        // Without power, only the lengths of the first model take something.
        if self.on == 0 { if self.advance | self.color == 0 && matches!(r, 1 | 6 | 0x0B | 0x10) { self.v[r / 5].len = if r == 0x0B { 256 - x as u16 } else { 64 - (x as u16 & 63) }; } return; }
        let old = std::mem::replace(&mut self.regs[r], x);
        if r >= 0x14 { return; }
        let k = r / 5;
        match r % 5 {
            1 => self.v[k].len = if k == 2 { 256 - x as u16 } else { 64 - (x as u16 & 63) },
            0 | 2 => {
                if r == 0 && self.down != 0 && x & 8 == 0 { self.v[0].on = 0; }
                // Some games change the volume of a playing voice this way.
                if r % 5 == 2 && k != 2 && self.v[k].on != 0 && old & 7 == 0 && x & 8 != 0 && old & 8 != 0 { self.v[k].volume = self.v[k].volume + 1 & 15; }
                if !self.dac(k) { self.v[k].on = 0; }
            }
            3 if k == 3 => {}
            _ => {
                if k < 3 { self.v[k].freq = self.regs[k * 5 + 3] as u16 | (self.regs[k * 5 + 4] as u16 & 7) << 8; self.v[k].period = (2048 - self.v[k].freq as u32) * if k == 2 { 2 } else { 4 }; }
                if r % 5 != 4 { return; }
                // Turning the length on at the wrong moment takes one away at once.
                if self.step & 1 == 1 && old & 0x40 == 0 && x & 0x40 != 0 { self.shorten(k); }
                if x & 0x80 != 0 { self.strike(k); }
            }
        }
        if k == 3 { let x = self.regs[0x12]; let d = x as u32 & 7; self.v[3].period = (if d == 0 { 8 } else { d * 16 }) << (x >> 4); }
    }
    fn strike(&mut self, k: usize) {
        let dac = self.dac(k);
        let r = self.regs[k * 5 + 2];
        let v = &mut self.v[k];
        v.on = dac as u8;
        if v.len == 0 { v.len = if k == 2 { 256 } else { 64 }; if self.step & 1 == 1 && self.regs[k * 5 + 4] & 0x40 != 0 { v.len -= 1; } }
        v.volume = r >> 4;
        v.tick = if r & 7 == 0 { 8 } else { r & 7 };
        v.timer = v.period.max(2) + if k == 2 { 6 } else { 0 };
        if k == 2 { v.place = 0; }
        if k == 3 { self.noise = 0x7FFF; let x = self.regs[0x12]; let d = x as u32 & 7; v.timer = (if d == 0 { 8 } else { d * 16 }) << (x >> 4); }
        if k == 0 {
            let s = self.regs[0];
            (self.shadow, self.down) = (self.v[0].freq, 0);
            self.sweep = if s >> 4 & 7 == 0 { 8 } else { s >> 4 & 7 };
            self.sweeping = (s & 0x77 != 0) as u8;
            if s & 7 != 0 { self.swept(); }
        }
    }
}

/// Removes what never moves: the loudspeaker does not get it either.
#[derive(Default, Clone, Copy)]
pub struct Level([f32; 2]);
impl Level { pub fn take(&mut self, k: usize, v: f32) -> i16 { self.0[k] += (v - self.0[k]) * 0.0009; (v - self.0[k]).clamp(-32768.0, 32767.0) as i16 } }

#[test]
fn a_note_still_ends_after_power_came_back() {
    let mut p = Psg::new(false);
    p.run(10, |_| ());
    for (r, v) in [(0x16, 0), (0x16, 0x80), (6, 0x3F), (7, 0xF0), (9, 0xC0)] { p.write(r, v); }
    assert_eq!(p.read(0x16) & 2, 2);
    p.run(20_000, |_| ());
    assert_eq!(p.read(0x16) & 2, 0);
}
#[test]
fn a_square_has_its_pitch() {
    let mut p = Psg::new(false);
    for (r, v) in [(0x14, 0x77), (0x15, 0x11), (1, 0x80), (2, 0xF0), (3, 0x00), (4, 0x84)] { p.write(r, v); }
    // 1024 below 2048: 128 turns a second.
    let mut s = vec![];
    p.run(4_194_304, |v| s.push(v[0]));
    assert_eq!(s.len(), RATE as usize);
    assert_eq!(s.windows(2).filter(|w| w[0] == 0 && w[1] > 0).count(), 128);
    assert_eq!(*s.iter().max().unwrap(), 15 * 8 * SAMPLE);
}
