//! The Game Boy and the Game Boy Color around their processor: memory map, cartridges, picture, timer, and the clock that drives everything.
//! The clock counts 8388608 a second: a dot of the picture takes 2, whatever the speed of the processor.
use crate::{asm::Asm, cheats::{self, Op, Patch}, gpu, jit::{Jit, MARKS}, psg::{self, Level, Psg}, sm83::{self, Bus, Cpu, Map, DOUBLE, STEP}};
use std::alloc::{alloc_zeroed, dealloc, handle_alloc_error, Layout};

// Places in `mem`.
const WRAM: usize = 0;
const VRAM: usize = 0x8000;
/// FF00: only its upper half is memory.
pub const HIGH: usize = 0xC000;
const OAM: usize = 0xC100;
/// Colours of the layers, then of the sprites.
const PAL: usize = 0xC200;
/// What the cartridge keeps, and after 128K, its clock.
const KEPT: usize = 0x10000;
const CLOCK: usize = 0x30000;
const NEVER: u64 = u64::MAX;
const LINE: u64 = 912;
const PICTURE: u64 = LINE * 154;
pub const W: usize = 160;
pub const H: usize = 144;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Chip { None, Mbc1, Multi, Mbc2, Mbc3, Mbc5, Mbc7, Mmm01, Huc1, Huc3, Camera, Tree, Tama }

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Io {
    pub r: [u8; 256], pub frame: u64, frame_at: u64, line_at: u64, ev_at: u64,
    /// Clocks at the start of the divider; steps of the timer already counted; its next overflow; end of a transfer by cable.
    div_at: u64, base: u64, due: u64, wire: u64,
    y: u32, phase: u32, edge: u32, first: u32, x: u32, level: u32, open: u32, row: u32, used: u32, moving: u32,
    from: u32, to: u32, pressed: u32, double: u32,
    // Cartridge: registers as written, then what they lead to.
    lo: u32, hi: u32, mode: u32, on: u32, base_bank: u32, bank: u32, ram: u32, locked: u32,
    latch: [u8; 8],
    /// Sensor of the chip 7 and its small memory.
    lean: [u16; 2], pins: u32, bits: u32, count: u32, out: u32, left: u32, open_mem: u32,
}

#[repr(C)]
pub struct Gb {
    /// Everything the processor can write and run.
    pub mem: [u8; MARKS],
    /// Must follow `mem`: where code was translated from.
    pub marks: [u8; MARKS],
    pub cpu: Cpu, pub io: Io, pub psg: Psg,
    // Below: nothing that a saved state holds.
    pub map: Map,
    pub rom: Vec<u8>, pub chip: Chip, pub color: bool, room: usize, battery: bool, clock: bool,
    pub jit: Jit, bus: Bus, pub pcm: Vec<[i16; 2]>, level: Level,
    pub dots: Vec<u32>, pub skip: bool, pub colors: Box<[u32; 32768]>, inks: [u32; 64], stale: bool,
    /// The four shades of the layers and of both kinds of sprites, for games without colours.
    pub shades: [[u32; 4]; 3],
    pub keys: u16, odd: bool,
    /// Cheat codes; and the bytes of the game that they replaced.
    codes: Vec<Vec<Op>>, pub undo: Vec<(usize, u8)>,
    /// One instruction at a time, always: slower, to check the blocks against.
    pub step: bool,
    pub ahead: usize,
}
const SCALE: [(u8, u8); H] = [(1, 1); H];

/// A machine in memory that never moves: the native code holds its addresses.
pub struct Console(*mut Gb);
unsafe impl Send for Console {}
impl std::ops::Deref for Console { type Target = Gb; fn deref(&self) -> &Gb { unsafe { &*self.0 } } }
impl std::ops::DerefMut for Console { fn deref_mut(&mut self) -> &mut Gb { unsafe { &mut *self.0 } } }
impl Drop for Console { fn drop(&mut self) { unsafe { std::ptr::drop_in_place(self.0); dealloc(self.0 as *mut u8, Layout::new::<Gb>()); } } }

const LOGO: [u8; 8] = [0xCE, 0xED, 0x66, 0x66, 0xCC, 0x0D, 0x00, 0x0B];

impl Console {
    pub fn new(mut rom: Vec<u8>) -> Result<Console, String> {
        if rom.len() < 0x150 { return Err(crate::lang::tr("FICHIER TROP PETIT", "FILE TOO SMALL").into()); }
        rom.truncate(8 << 20);
        let kind = rom[0x147];
        let size = rom.len();
        let multi = size >= 0x44000 && rom[0x40104..0x4010C] == LOGO;
        let chip = match kind {
            1..=3 => if multi && size == 1 << 20 { Chip::Multi } else { Chip::Mbc1 },
            5 | 6 => Chip::Mbc2, 0x0B..=0x0D => Chip::Mmm01, 0x0F..=0x13 => Chip::Mbc3, 0x19..=0x1E => Chip::Mbc5, 0x22 => Chip::Mbc7, 0xFC => Chip::Camera, 0xFD => Chip::Tama, 0xFE => Chip::Huc3, 0xFF => Chip::Huc1,
            _ if size > 0x8000 => if kind == 0 || kind == 0xC0 { Chip::Tree } else { Chip::Mbc5 },
            _ => Chip::None,
        };
        let room = match chip { Chip::Mbc2 => 0x200, Chip::Mbc7 => 0x100, Chip::Tama => 0x20, _ => match rom[0x149] { 1 | 2 => 0x2000, 3 => 0x8000, 4 => 0x20000, 5 => 0x10000, _ => if matches!(kind, 2 | 3 | 8 | 9 | 0x0C | 0x0D | 0x10 | 0x12 | 0x13 | 0x1A | 0x1B | 0x1D | 0x1E | 0xFC..=0xFF) { 0x2000 } else { 0 } } };
        let battery = matches!(kind, 3 | 6 | 9 | 0x0D | 0x0F | 0x10 | 0x13 | 0x1B | 0x1E | 0x22 | 0xFC..=0xFF);
        let color = rom[0x143] & 0x80 != 0;
        // The size becomes a power of two: smaller chips answer several times.
        let full = size.max(0x8000).next_power_of_two();
        while rom.len() < full { let n = rom.len().min(full - rom.len()); rom.extend_from_within(..n); }
        unsafe {
            let layout = Layout::new::<Gb>();
            let p = alloc_zeroed(layout) as *mut Gb;
            if p.is_null() { handle_alloc_error(layout); }
            let mut jit = Jit::new(&raw mut (*p).cpu as usize, p as usize, &raw mut (*p).map as usize, sm83::KEY_AT, sm83::CYC_AT, 1);
            let bus = Bus::new(&mut jit);
            (&raw mut (*p).jit).write(jit);
            (&raw mut (*p).bus).write(bus);
            (&raw mut (*p).rom).write(rom);
            (&raw mut (*p).chip).write(chip);
            (&raw mut (*p).color).write(color);
            (&raw mut (*p).room).write(room);
            (&raw mut (*p).battery).write(battery);
            (&raw mut (*p).clock).write(matches!(kind, 0x0F | 0x10));
            (&raw mut (*p).pcm).write(Vec::with_capacity(psg::ROOM));
            (&raw mut (*p).level).write(Level::default());
            (&raw mut (*p).dots).write(vec![0; W * H]);
            (&raw mut (*p).colors).write(vec![0; 32768].try_into().unwrap());
            (&raw mut (*p).codes).write(vec![]);
            (&raw mut (*p).undo).write(vec![]);
            (&raw mut (*p).shades).write([[0xFFFFFF, 0xAAAAAA, 0x555555, 0]; 3]);
            let mut c = Console(p);
            c.mem[KEPT..CLOCK].fill(0xFF);
            let now = seconds();
            c.mem[CLOCK..CLOCK + 8].copy_from_slice(&now.to_le_bytes());
            c.tint(0);
            c.reset();
            Ok(c)
        }
    }
    /// Runs to the next vertical blank.
    pub fn frame(&mut self) {
        self.pcm.clear();
        if !self.codes.is_empty() { let l = std::mem::take(&mut self.codes); cheats::run(&l, &mut **self); self.codes = l; }
        let new = self.keys as u32 & !self.io.pressed;
        self.io.pressed = self.keys as u32;
        if new != 0 { self.io.r[0x0F] |= 16; }
        let f = self.io.frame;
        let mut out = vec![];
        while self.io.frame == f { unsafe { run(self.0, &mut out); } }
        self.sound();
    }
}
/// Above an address: what the code said of the bank, `80` and on for the cartridge, `90` and on for the console.
impl cheats::Memory for Gb {
    fn peek(&mut self, at: u32, _: u32) -> u32 { self.read(at & 0xFFFF) as u32 }
    fn poke(&mut self, at: u32, v: u32, _: u32) {
        let (kind, at, v) = (at as usize >> 16, at as usize & 0xFFFF, v as u8);
        match at {
            // Written even while the game keeps it locked.
            0xA000..0xC000 => if self.room > 0 {
                let bank = if kind >> 4 == 8 { kind & 15 } else { self.io.ram as usize & 15 };
                let to = KEPT + (bank * 0x2000 + at - 0xA000) % self.room;
                self.store(to, if self.chip == Chip::Mbc2 { v | 0xF0 } else { v });
            },
            0xD000..0xE000 if kind >> 4 == 9 && self.color => self.store(WRAM + (kind & 7).max(1) * 0x1000 + at - 0xD000, v),
            _ => self.write(at as u32, v),
        }
    }
}
fn seconds() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

impl Gb {
    /// The console is turned off and on. What the cartridge keeps stays.
    pub fn reset(&mut self) {
        self.mem[..KEPT].fill(0);
        self.cpu = Cpu::default();
        // B and C, D and E, H and L change places in memory.
        self.cpu.r = if self.color { [0, 0, 0x56, 0xFF, 0x0D, 0, 0, 0x11] } else { [0x13, 0, 0xD8, 0, 0x4D, 1, 0, 1] };
        (self.cpu.sp, self.cpu.c, self.cpu.h) = (0xFFFE, !self.color as u8, if self.color { 0 } else { 16 });
        self.io = unsafe { std::mem::zeroed() };
        for (r, v) in [(0x00, 0x30), (0x0F, 1), (0x40, 0x91), (0x47, 0xFC), (0x48, 0xFF), (0x49, 0xFF), (0x02, 0x7E), (0x55, 0xFF)] { self.io.r[r] = v; }
        self.io.div_at = 0u64.wrapping_sub(if self.color { 0x1EA0 } else { 0xABCC } * 2);
        (self.io.due, self.io.wire) = (NEVER, NEVER);
        (self.io.lo, self.io.bank) = (1, 1);
        if self.chip == Chip::Mmm01 { let n = self.rom.len() as u32 >> 14; (self.io.base_bank, self.io.bank) = (n - 2, n - 1); }
        if self.chip == Chip::None { self.io.on = 1; }
        self.mem[PAL..PAL + 128].fill(0xFF);
        self.psg = Psg::new(false);
        self.psg.color = self.color as u8;
        self.io.ev_at = 0;
        self.io.phase = 1;
        self.io.y = 153;
        self.io.line_at = 0u64.wrapping_sub(LINE);
        self.stale = true;
        self.dots.fill(0xFFFFFF);
        self.remap();
        self.cpu.key = 0x100 | self.cpu.banks[0];
        self.jit.flush();
        self.marks.fill(0);
        self.explore();
    }
    /// 0: colours as games send them; 1: as the screen of the console showed them.
    pub fn tint(&mut self, kind: u8) { for (c, o) in self.colors.iter_mut().enumerate() { *o = gpu::color(c as u32, kind * 2); } self.stale = true; }
    pub fn source(&self) -> crate::filter::Source<'_> { crate::filter::Source { dots: &self.dots, stride: W, sub: W, left: 0, w: W, h: H, scale: &SCALE } }

    // ---- Memory map ----
    fn remap(&mut self) {
        let host = self.mem.as_ptr() as usize;
        let double = if self.io.double != 0 { DOUBLE } else { 0 };
        self.rom_map();
        let r = &self.io.r;
        let (vram, wram) = (if self.color { r[0x4F] as usize & 1 } else { 0 }, if self.color { (r[0x70] as usize & 7).max(1) } else { 1 });
        for p in 0x80..0x100usize {
            let at = match p { 0x80..0xA0 => VRAM + vram * 0x2000 + (p - 0x80 << 8), 0xA0..0xC0 => continue, 0xC0..0xFE => { let k = p & 0x1F; WRAM + if k < 16 { 0 } else { (wram - 1) * 0x1000 } + (k << 8) } 0xFE => OAM, _ => { (self.map.rd[p], self.map.wr[p]) = (0, 0); continue } };
            let h = (host + at).wrapping_sub(p << 8);
            (self.map.rd[p], self.map.wr[p]) = (h, h);
        }
        for k in 8..16 { self.cpu.banks[k] = double | match k { 8 | 9 => (vram as u32) << 16, 13 => (wram as u32) << 16, _ => 0 }; }
        self.ram_map();
    }
    fn rom_map(&mut self) {
        let double = if self.io.double != 0 { DOUBLE } else { 0 };
        let mask = (self.rom.len() >> 14) as u32 - 1;
        for (half, bank) in [self.io.base_bank & mask, self.io.bank & mask].into_iter().enumerate() {
            let h = (self.rom.as_ptr() as usize + bank as usize * 0x4000).wrapping_sub(half * 0x4000);
            if self.map.rd[half * 64] == h && self.cpu.banks[half * 4] == bank << 16 | double { continue; }
            self.map.rd[half * 64..(half + 1) * 64].fill(h);
            self.cpu.banks[half * 4..(half + 1) * 4].fill(bank << 16 | double);
            // The code that asked may be gone.
            if self.cpu.key as usize >> 14 & 3 == half { self.cpu.next = 0; }
        }
    }
    fn ram_map(&mut self) {
        let plain = self.io.on != 0 && self.room >= 0x2000 && match self.chip { Chip::Mbc2 | Chip::Mbc7 | Chip::Tama => false, Chip::Mbc3 => self.io.ram < 8, Chip::Camera => self.io.ram < 16, _ => true };
        let bank = self.io.ram as usize & (self.room >> 13).max(1) - 1;
        let h = if plain { (self.mem.as_ptr() as usize + KEPT + bank * 0x2000).wrapping_sub(0xA000) } else { 0 };
        self.map.rd[0xA0..0xC0].fill(h);
        self.map.wr[0xA0..0xC0].fill(if self.chip == Chip::Camera && self.io.on == 2 { 0 } else { h });
        let double = if self.io.double != 0 { DOUBLE } else { 0 };
        self.cpu.banks[10..12].fill((bank as u32) << 16 | double);
    }
    fn peek(&self, at: u16) -> u8 {
        let page = self.map.rd[at as usize >> 8];
        if page != 0 { return unsafe { *(page.wrapping_add(at as usize) as *const u8) }; }
        if (0xFF80..0xFFFF).contains(&at) { self.mem[HIGH + (at as usize & 255)] } else { 0xFF }
    }
    pub fn read(&mut self, at: u32) -> u8 {
        if self.map.rd[at as usize >> 8] != 0 { return self.peek(at as u16); }
        match at { 0xA000..0xC000 => self.ram_read(at as usize & 0x1FFF), 0xFF80..=0xFFFE => self.mem[HIGH + (at as usize & 255)], 0xFF00.. => { self.late(); self.register(at as usize & 255) } _ => 0xFF }
    }
    pub fn write(&mut self, at: u32, v: u8) {
        let page = self.map.wr[at as usize >> 8];
        if page != 0 { return self.store(page.wrapping_add(at as usize).wrapping_sub(self.mem.as_ptr() as usize), v); }
        match at { 0..0x8000 => self.ask(at, v), 0xA000..0xC000 => self.ram_write(at as usize & 0x1FFF, v), 0xFF80..=0xFFFE => self.store(HIGH + (at as usize & 255), v), 0xFF00.. => { self.late(); self.set(at as usize & 255, v); } _ => {} }
    }
    fn store(&mut self, at: usize, v: u8) { self.mem[at] = v; if self.marks[at] != 0 { self.rewritten(at); } }
    pub fn rewritten(&mut self, at: usize) {
        if self.marks[at] != 0 && self.jit.changed(at as u32) { self.cpu.next = 0; }
        self.marks[at] = 0;
    }

    // ---- Cheat codes ----
    /// Between two pictures: these codes, and no others.
    pub fn cheat(&mut self, ops: Vec<Vec<Op>>, patches: &[Patch]) {
        self.codes = ops;
        if self.undo.is_empty() && patches.is_empty() { return; }
        for (at, v) in std::mem::take(&mut self.undo).into_iter().rev() { self.rom[at] = v; }
        for p in patches {
            let from = if p.at < 0x4000 { 0..1 } else { 1..self.rom.len() >> 14 };
            for bank in from {
                let at = bank * 0x4000 + (p.at as usize & 0x3FFF);
                if p.was.is_none_or(|w| w == self.rom[at]) { self.undo.push((at, self.rom[at])); self.rom[at] = p.to as u8; }
            }
        }
        self.jit.flush();
        self.marks.fill(0);
        self.explore();
        self.cpu.next = 0;
    }

    // ---- Cartridges ----
    fn ask(&mut self, at: u32, v: u8) {
        let io = &mut self.io;
        let x = v as u32;
        let part = at >> 13;
        match self.chip {
            Chip::None | Chip::Tama => return,
            // The address chooses, not the value.
            Chip::Tree => { if at < 0x4000 { (io.base_bank, io.bank) = ((at & 255) * 2, (at & 255) * 2 + 1); } }
            Chip::Mbc1 | Chip::Multi => {
                match part { 0 => io.on = (x & 15 == 10) as u32, 1 => io.lo = (x & 31).max(1), 2 => io.hi = x & 3, _ => io.mode = x & 1 }
                let high = io.hi << if self.chip == Chip::Multi { 4 } else { 5 };
                io.bank = high | io.lo & if self.chip == Chip::Multi { 15 } else { 31 };
                (io.base_bank, io.ram) = if io.mode != 0 { (high, io.hi) } else { (0, 0) };
            }
            Chip::Mbc2 => if at < 0x4000 { if at & 0x100 == 0 { io.on = (x & 15 == 10) as u32; } else { io.bank = (x & 15).max(1); } },
            Chip::Mbc3 => match part {
                0 => io.on = (x & 15 == 10) as u32, 1 => io.bank = x.max(1) & if self.rom.len() > 2 << 20 { 255 } else { 127 }, 2 => io.ram = x & 15,
                _ => { if x == 1 { let t = self.time(); self.io.latch = t; } return; }
            },
            Chip::Mbc5 => match at >> 12 { 0 | 1 => io.on = (x & 15 == 10) as u32, 2 => io.bank = io.bank & 0x100 | x, 3 => io.bank = io.bank & 255 | (x & 1) << 8, 4 | 5 => io.ram = x & if (0x1C..0x1F).contains(&self.rom[0x147]) { 7 } else { 15 }, _ => {} },
            Chip::Mbc7 => match part { 0 => io.on = (x & 15 == 10) as u32, 1 => io.bank = x & 127, 2 => io.hi = (x == 0x40) as u32, _ => {} },
            Chip::Huc1 => match part { 0 => io.on = 1 + (x == 14) as u32, 1 => io.bank = (x & 63).max(1), 2 => io.ram = x & 3, _ => {} },
            Chip::Huc3 => match part { 0 => { io.mode = x & 15; io.on = (x & 15 == 10 || x & 15 == 0) as u32; } 1 => io.bank = (x & 127).max(1), 2 => io.ram = x & 15, _ => {} },
            Chip::Camera => match part { 0 => io.on = 2 - (x & 15 == 10) as u32, 1 => io.bank = (x & 63).max(1), 2 => io.ram = x & 31, _ => {} },
            Chip::Mmm01 => {
                match part {
                    0 => { io.on = (x & 15 == 10) as u32; if x & 64 != 0 { io.locked = 1; } }
                    1 => io.lo = if io.locked != 0 { io.lo & !31 | x & 31 } else { x & 127 },
                    2 => { io.ram = x & 3; if io.locked == 0 { io.hi = x >> 4 & 3; } }
                    _ => if io.locked == 0 { io.mode = x >> 2 & 15; }
                }
                if io.locked != 0 {
                    let (out, keep) = (io.hi << 7 | io.lo & 0x60, io.mode << 1);
                    io.base_bank = out | io.lo & keep;
                    io.bank = out | io.lo & 31 | (io.lo & 31 & !keep == 0) as u32;
                }
            }
        }
        if matches!(part, 0 | 2 | 3) || self.chip == Chip::Mbc2 { self.ram_map(); }
        self.rom_map();
    }
    fn ram_read(&mut self, at: usize) -> u8 {
        let io = &self.io;
        match self.chip {
            Chip::Mbc2 if io.on != 0 => self.mem[KEPT + (at & 511)] | 0xF0,
            Chip::Mbc3 if io.on != 0 && io.ram >= 8 => io.latch[(io.ram as usize - 8).min(7)],
            Chip::Mbc7 if io.on != 0 && io.hi != 0 && at < 0x1000 => match at >> 4 { 2 => io.lean[0] as u8, 3 => (io.lean[0] >> 8) as u8, 4 => io.lean[1] as u8, 5 => (io.lean[1] >> 8) as u8, 6 => 0, 8 => (io.pins & 0xC2) as u8 | io.out as u8 & 1, _ => 0xFF },
            // Registers one after the other: `lo` chooses; `latch` holds what was written.
            // shortcut: its clock always answers zero, do it if someone raises a Tamagotchi for days.
            Chip::Tama => { let v = if io.latch[6] >> 1 == 1 { self.mem[KEPT + (io.latch[6] as usize & 1) * 16 + io.latch[7] as usize] } else { 0 }; 0xF0 | match io.lo { 10 => 1, 12 => v & 15, 13 => v >> 4, _ => 15 } }
            Chip::Huc1 if io.on == 2 => 0xC0,
            Chip::Huc3 => 1,
            Chip::Camera if io.ram >= 16 => 0,
            _ => 0xFF,
        }
    }
    fn ram_write(&mut self, at: usize, v: u8) {
        match self.chip {
            Chip::Mbc2 if self.io.on != 0 => self.mem[KEPT + (at & 511)] = v | 0xF0,
            Chip::Mbc3 if self.io.on != 0 && self.io.ram >= 8 && self.clock => {
                let mut t = self.time();
                t[(self.io.ram as usize - 8).min(7)] = v;
                self.io.latch = t;
                let n = t[0] as u64 + t[1] as u64 * 60 + t[2] as u64 * 3600 + (t[3] as u64 | (t[4] as u64 & 1) << 8) * 86400;
                // Stopped: how much it counted; running: when it was zero.
                let stopped = t[4] >> 6 & 1;
                let kept = if stopped != 0 { n } else { seconds().wrapping_sub(n) };
                self.mem[CLOCK..CLOCK + 8].copy_from_slice(&kept.to_le_bytes());
                self.mem[CLOCK + 8] = stopped;
            }
            Chip::Tama => {
                let io = &mut self.io;
                if at & 1 != 0 { io.lo = v as u32 & 15; return; }
                if io.lo > 7 { return; }
                io.latch[io.lo as usize] = v & 15;
                let l = io.latch;
                match io.lo { 0 | 1 => { io.bank = (l[1] as u32 & 1) << 4 | l[0] as u32; self.rom_map(); } 7 if l[6] >> 1 == 0 => self.mem[KEPT + (l[6] as usize & 1) * 16 + l[7] as usize] = l[5] << 4 | l[4], _ => {} }
            }
            Chip::Mbc7 if self.io.on != 0 && self.io.hi != 0 && at < 0x1000 => self.sensor(at >> 4, v),
            _ => {}
        }
    }
    /// Seconds, minutes, hours, days, then the ninth bit of the days, stopped, too many days.
    fn time(&self) -> [u8; 8] {
        let kept = u64::from_le_bytes(self.mem[CLOCK..CLOCK + 8].try_into().unwrap());
        let stopped = self.mem[CLOCK + 8] & 1;
        let n = if stopped != 0 { kept } else { seconds().wrapping_sub(kept) };
        let d = n / 86400;
        [(n % 60) as u8, (n / 60 % 60) as u8, (n / 3600 % 24) as u8, d as u8, (d >> 8) as u8 & 1 | stopped << 6 | ((d > 511) as u8) << 7, 0xFF, 0xFF, 0xFF]
    }
    /// Chip 7: how the console leans, then its memory of 128 words behind three pins.
    fn sensor(&mut self, r: usize, v: u8) {
        let keys = self.keys;
        let io = &mut self.io;
        match r {
            0 if v == 0x55 => io.lean = [0x8000; 2],
            1 if v == 0xAA => { let way = |less: u16, more: u16| 0x81D0u16.wrapping_add_signed(0x70 * ((keys >> less & 1) as i16 - (keys >> more & 1) as i16)); io.lean = [way(5, 4), way(6, 7)]; }
            8 => {
                let old = std::mem::replace(&mut io.pins, v as u32);
                if v & 0x80 == 0 { (io.bits, io.count, io.left) = (0, 0, 0); io.out = 1; return; }
                if v & 0x40 == 0 || old & 0x40 != 0 { return; }
                if io.left > 0 { io.left -= 1; io.out = io.bits >> io.left & 1; return; }
                if io.count == 0 && v & 2 == 0 { return; }
                io.bits = io.bits << 1 | (v >> 1 & 1) as u32;
                io.count += 1;
                // A one, two bits for what to do, eight for where, sixteen for what.
                let long = |n: u32, b: u32| if n == 11 { b } else { b >> 16 };
                if io.count != 11 && io.count != 27 { return; }
                let c = long(io.count, io.bits);
                let (what, at) = (c >> 8 & 3, KEPT + (c as usize & 127) * 2);
                let word = [(io.bits >> 8) as u8, io.bits as u8];
                match (io.count, what) {
                    (11, 2) => { io.bits = (self.mem[at] as u32) << 8 | self.mem[at + 1] as u32; io.left = 16; io.out = 0; io.count = 0; }
                    (11, 3) => { if io.open_mem != 0 { self.mem[at..at + 2].fill(0xFF); } io.count = 0; io.bits = 0; }
                    (11, 0) if c >> 6 & 3 != 1 => { match c >> 6 & 3 { 3 => io.open_mem = 1, 0 => io.open_mem = 0, _ => if io.open_mem != 0 { self.mem[KEPT..KEPT + 256].fill(0xFF); } } io.count = 0; io.bits = 0; }
                    (27, k) => { if io.open_mem != 0 { if k == 1 { self.mem[at..at + 2].copy_from_slice(&word); } else { for w in self.mem[KEPT..KEPT + 256].chunks_mut(2) { w.copy_from_slice(&word); } } } io.count = 0; io.bits = 0; io.out = 1; }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    // ---- Registers ----
    /// What was due before this access.
    fn late(&mut self) { if self.cpu.cyc >= self.cpu.next && self.cpu.next != 0 { self.events(); if self.asked() != 0 { self.cpu.next = 0; } } }
    fn asked(&self) -> u8 { self.io.r[0xFF] & self.io.r[0x0F] & 31 }
    fn dot(&self) -> u64 { (self.cpu.cyc - self.io.line_at.min(self.cpu.cyc)) / 2 }
    fn lit(&self) -> bool { self.io.r[0x40] & 0x80 != 0 }
    fn ly(&self) -> u8 { if self.io.y == 153 && self.io.phase == 1 { 0 } else { self.io.y as u8 } }
    fn mode(&self) -> u8 {
        if !self.lit() { return 0; }
        if self.io.y > 143 { return 1; }
        if self.io.phase == 1 { return 0; }
        if self.dot() < 80 { if self.io.first != 0 { 0 } else { 2 } } else { 3 }
    }
    fn register(&mut self, r: usize) -> u8 {
        let raw = self.io.r[r];
        match r {
            0x00 => { let k = self.keys as u8; let mut v = 15; if raw & 16 == 0 { v &= !(k >> 4); } if raw & 32 == 0 { v &= !k; } 0xC0 | raw & 0x30 | v & 15 }
            0x01 | 0x06 | 0x40 | 0x42 | 0x43 | 0x45..=0x4B | 0xFF => raw,
            0x02 => raw | if self.color { 0x7C } else { 0x7E },
            0x04 => { self.cpu.timed = 1; (self.ticks() >> 8) as u8 }
            0x05 => { self.cpu.timed = 1; self.count(); self.io.r[5] }
            0x07 => raw | 0xF8,
            0x0F => raw | 0xE0,
            0x10..=0x3F => { self.cpu.timed = 1; self.sound(); self.psg.read(r - 0x10) }
            0x41 => { let m = self.mode(); if m == 2 || self.io.first != 0 { self.cpu.timed = 1; } 0x80 | raw & 0x78 | (self.ly() == self.io.r[0x45]) as u8 * 4 | m }
            0x44 => self.ly(),
            _ if !self.color => 0xFF,
            0x4D => 0x7E | (self.io.double as u8) << 7 | raw & 1,
            0x4F => raw | 0xFE,
            0x55 => if self.io.moving != 0 { raw & 0x7F } else { raw | 0x80 },
            0x56 => raw | 0x3E,
            0x68 | 0x6A => raw | 0x40,
            0x69 | 0x6B => self.mem[PAL + (r >> 1 & 1 ^ 0) * 64 + (self.io.r[r - 1] as usize & 63)],
            0x6C => raw | 0xFE,
            0x70 => raw | 0xF8,
            0x72..=0x74 => raw,
            0x75 => raw | 0x8F,
            0x76 | 0x77 => 0,
            _ => 0xFF,
        }
    }
    fn set(&mut self, r: usize, v: u8) {
        let old = self.io.r[r];
        // The rest of the line, if it changes while being drawn.
        if matches!(r, 0x40 | 0x42 | 0x43 | 0x47..=0x4B) && old != v && self.lit() && self.io.y < 144 && self.io.phase == 0 { let d = self.dot(); if d > 92 { self.draw((d as usize - 92).min(W)); } }
        match r {
            0x04 => {
                self.count();
                if self.io.r[7] & 4 != 0 && self.ticks() & (PERIOD[self.io.r[7] as usize & 3] / 2) != 0 { self.step(1); }
                (self.io.div_at, self.io.base) = (self.cpu.cyc, 0);
                return self.plan_timer();
            }
            0x05..=0x07 => {
                self.count();
                self.io.r[r] = v;
                if r == 7 { self.io.base = self.ticks() / PERIOD[v as usize & 3]; }
                return self.plan_timer();
            }
            0x02 => { self.io.r[2] = v; self.io.wire = if v & 0x81 == 0x81 { self.cpu.cyc + if self.color && v & 2 != 0 { 256 } else { 8192 } >> self.io.double } else { NEVER }; return self.plan(); }
            0x0F | 0xFF => { self.io.r[r] = v; self.cpu.next = 0; return; }
            0x10..=0x3F => { self.sound(); return self.psg.write(r - 0x10, v); }
            0x40 => {
                self.io.r[r] = v;
                if (old ^ v) & 0x80 == 0 { return; }
                let now = self.cpu.cyc;
                if v & 0x80 != 0 { let io = &mut self.io; (io.y, io.phase, io.first, io.line_at, io.x, io.row, io.used) = (0, 0, 1, now, 0, 0, 0); io.open = (io.r[0x4A] == 0) as u32; self.io.ev_at = now + self.wide() * 2; self.stat(2); }
                else { self.dots.fill(if self.color { self.colors[0x7FFF] } else { self.shades[0][0] }); let io = &mut self.io; (io.y, io.phase, io.level) = (0, 2, 0); io.ev_at = now.max(io.frame_at + PICTURE); }
                return self.plan();
            }
            0x41 => {
                self.io.r[r] = v & 0x78;
                // The first model takes every reason for a moment.
                if !self.color && self.lit() && self.mode() != 3 && self.io.level == 0 { self.io.r[0x0F] |= 2; self.cpu.next = 0; }
                let m = self.mode();
                return self.stat(m);
            }
            0x44 => return,
            0x45 => { self.io.r[r] = v; if self.lit() { let m = self.mode(); self.stat(m); } return; }
            0x46 => {
                self.io.r[r] = v;
                let from = (if v > 0xDF { v & 0xDF } else { v }) as u32;
                for k in 0..160 { self.mem[OAM + k] = self.read(from << 8 | k as u32); }
                return;
            }
            _ => {}
        }
        if (0x4C..0x80).contains(&r) && !self.color { return; }
        self.io.r[r] = v;
        match r {
            0x4D => self.io.r[r] = v & 1,
            0x4F | 0x70 => { self.remap(); if self.cpu.key & 0xFFFF >= 0x8000 { self.cpu.next = 0; } }
            0x55 => {
                if self.io.moving != 0 && v & 0x80 == 0 { self.io.moving = 0; self.io.r[r] = v | 0x80; return; }
                let g = &self.io.r;
                (self.io.from, self.io.to) = ((g[0x51] as u32) << 8 | g[0x52] as u32 & 0xF0, (g[0x53] as u32 & 0x1F) << 8 | g[0x54] as u32 & 0xF0);
                if v & 0x80 != 0 { self.io.moving = 1; if !self.lit() || self.mode() == 0 { self.piece(); } } else { self.io.moving = 0; for _ in 0..=v { self.carry(); } self.io.r[r] = 0xFF; }
            }
            0x69 | 0x6B => {
                let at = self.io.r[r - 1];
                if self.lit() && self.io.y < 144 && self.io.phase == 0 && self.dot() > 92 { let d = self.dot() as usize; self.draw((d - 92).min(W)); }
                self.mem[PAL + (r >> 1 & 1) * 64 + (at as usize & 63)] = v;
                if at & 0x80 != 0 { self.io.r[r - 1] = 0x80 | at + 1 & 63; }
                self.stale = true;
            }
            _ => {}
        }
    }
    /// One step of a transfer to the memory of the picture: 16 bytes.
    fn carry(&mut self) {
        let bank = (self.io.r[0x4F] as usize & 1) * 0x2000;
        for k in 0..16 { let v = self.peek((self.io.from + k) as u16); self.store(VRAM + bank + ((self.io.to + k) as usize & 0x1FFF), v); }
        self.io.from += 16;
        self.io.to += 16;
        self.cpu.cyc += 64;
    }
    fn piece(&mut self) { self.carry(); let n = self.io.r[0x55] & 0x7F; if n == 0 { self.io.moving = 0; self.io.r[0x55] = 0xFF; } else { self.io.r[0x55] = n - 1; } }
    /// The instruction that stops the console, or changes the speed of the processor.
    pub fn stop(&mut self) {
        if !self.color || self.io.r[0x4D] & 1 == 0 { return; }
        self.count();
        self.io.r[0x4D] = 0;
        self.io.double ^= 1;
        self.cpu.cyc += 16400;
        (self.io.div_at, self.io.base) = (self.cpu.cyc, 0);
        self.remap();
        let to = self.cpu.key & 0xFFFF;
        self.cpu.key = to | self.cpu.banks[to as usize >> 12];
        self.plan_timer();
        self.cpu.next = 0;
    }

    // ---- Timer and sound ----
    fn ticks(&self) -> u64 { self.cpu.cyc.wrapping_sub(self.io.div_at) >> (1 - self.io.double) }
    fn count(&mut self) {
        let c = self.io.r[7];
        if c & 4 == 0 { return; }
        let n = self.ticks() / PERIOD[c as usize & 3];
        let d = n - self.io.base;
        self.io.base = n;
        self.step(d);
    }
    fn step(&mut self, n: u64) {
        let (v, room) = (self.io.r[5] as u64 + n, 256 - self.io.r[6] as u64);
        if v < 256 { self.io.r[5] = v as u8; return; }
        self.io.r[5] = (self.io.r[6] as u64 + (v - 256) % room) as u8;
        self.io.r[0x0F] |= 4;
        self.cpu.next = 0;
    }
    fn plan_timer(&mut self) {
        let c = self.io.r[7];
        self.io.due = if c & 4 == 0 { NEVER } else { self.io.div_at.wrapping_add((self.io.base + 256 - self.io.r[5] as u64) * PERIOD[c as usize & 3] << (1 - self.io.double)) };
        if self.cpu.next != 0 { self.plan(); }
    }
    fn sound(&mut self) {
        let (pcm, level) = (&mut self.pcm, &mut self.level);
        self.psg.run(self.cpu.cyc / 2, |s| if pcm.len() < psg::ROOM { pcm.push([level.take(0, s[0] as f32 * 0.8), level.take(1, s[1] as f32 * 0.8)]); });
    }

    // ---- Time ----
    fn plan(&mut self) { self.cpu.next = self.io.ev_at.min(self.io.due).min(self.io.wire); }
    /// Interrupt of the picture: only when no reason held just before.
    fn stat(&mut self, mode: u8) {
        let e = self.io.r[0x41];
        let now = match mode { 0 => e & 8, 1 => e & 16, 2 => e & 32, _ => 0 } | if self.ly() == self.io.r[0x45] { e & 64 } else { 0 };
        if now != 0 && self.io.level == 0 { self.io.r[0x0F] |= 2; self.cpu.next = 0; }
        self.io.level = now as u32;
    }
    /// Dots before the horizontal blank.
    fn wide(&self) -> u64 {
        let c = self.io.r[0x40];
        let mut n = 252 + (self.io.r[0x43] as u64 & 7);
        if c & 2 != 0 {
            let h = if c & 4 != 0 { 16 } else { 8 };
            let y = self.io.y + 16;
            n += 6 * self.mem[OAM..OAM + 160].chunks(4).filter(|s| y.wrapping_sub(s[0] as u32) < h && s[1] < 168).count().min(10) as u64;
        }
        n
    }
    /// Everything due by now, then the time of what comes next.
    fn events(&mut self) {
        loop {
            let now = self.cpu.cyc;
            if self.io.due <= now { self.count(); self.plan_timer(); }
            if self.io.wire <= now { self.io.wire = NEVER; self.io.r[1] = 0xFF; self.io.r[2] &= 0x7F; self.io.r[0x0F] |= 8; }
            if self.io.ev_at > now { break; }
            match self.io.phase {
                0 => {
                    self.draw(W);
                    self.io.row += self.io.used;
                    (self.io.phase, self.io.first) = (1, 0);
                    self.io.ev_at = self.io.line_at + LINE;
                    self.stat(3);
                    self.stat(0);
                    if self.io.moving != 0 { self.piece(); }
                }
                1 => {
                    self.io.line_at = self.io.line_at.wrapping_add(LINE);
                    self.io.y = (self.io.y + 1) % 154;
                    let y = self.io.y;
                    if y < 144 {
                        if y == 0 { (self.io.open, self.io.row) = (0, 0); }
                        if self.io.r[0x4A] as u32 == y { self.io.open = 1; }
                        (self.io.phase, self.io.x, self.io.used) = (0, 0, 0);
                        self.io.ev_at = self.io.line_at + self.wide() * 2;
                        self.stat(2);
                    } else {
                        self.io.phase = if y == 153 { 3 } else { 1 };
                        self.io.ev_at = self.io.line_at + if y == 153 { 8 } else { LINE };
                        if y == 144 { self.io.r[0x0F] |= 1; self.io.frame += 1; self.io.frame_at = self.io.line_at; self.stat(2); }
                        self.stat(1);
                    }
                }
                // Screen off: pictures go on at the same pace.
                2 => { self.io.frame += 1; self.io.frame_at = self.io.ev_at; self.io.ev_at += PICTURE; }
                // The last line says it is the first almost at once.
                _ => { self.io.phase = 1; self.io.ev_at = self.io.line_at + LINE; self.stat(1); }
            }
        }
        self.plan();
    }

    // ---- Picture ----
    /// Draws the line up to dot `to`.
    fn draw(&mut self, to: usize) {
        let from = self.io.x as usize;
        if from >= to { return; }
        self.io.x = to as u32;
        let r = &self.io.r;
        let (c, y, wx) = (r[0x40], self.io.y as usize, r[0x4B] as usize);
        let layers = self.color || c & 1 != 0;
        let window = c & 32 != 0 && self.io.open != 0 && wx < W + 7 && layers;
        if window && to + 7 > wx { self.io.used = 1; }
        if self.skip { return; }
        let r = &self.io.r;
        let edge = if window { wx.saturating_sub(7).clamp(from, to) } else { to };
        let mut low = [0u8; W];
        if layers {
            if edge > from { self.strip(c & 8 != 0, y + r[0x42] as usize & 255, from + r[0x43] as usize, &mut low[from..edge]); }
            if to > edge { self.strip(c & 64 != 0, self.io.row as usize, edge + 7 - wx, &mut low[edge..to]); }
        }
        let mut top = [0u8; W];
        if c & 2 != 0 { self.sprites(y, c & 4 != 0, &mut top); }
        if self.color { if self.stale { self.stale = false; for k in 0..64 { self.inks[k] = self.colors[self.mem[PAL + k * 2] as usize | (self.mem[PAL + k * 2 + 1] as usize & 0x7F) << 8]; } } }
        else { let r = &self.io.r; for k in 0..4 { for (n, p) in [(0, 0x47), (32, 0x48), (36, 0x49)] { self.inks[n + k] = self.shades[if n == 0 { 0 } else { n / 4 - 7 }][(r[p] >> (k * 2) & 3) as usize]; } } }
        let always = self.color && c & 1 == 0;
        let inks = &self.inks;
        for ((o, &b), &s) in self.dots[y * W + from..y * W + to].iter_mut().zip(&low[from..to]).zip(&top[from..to]) {
            let sprite = s != 0 && (always || b & 3 == 0 || (s | b) & 0x80 == 0);
            *o = inks[if sprite { 32 | s as usize & 31 } else { b as usize & 31 }];
        }
    }
    /// Eight dots of a tile: `at` in the memory of the picture.
    fn eight(&self, at: usize, flip: bool) -> u64 {
        let (a, b) = (self.mem[VRAM + at], self.mem[VRAM + at + 1]);
        let (a, b) = if flip { (a.reverse_bits(), b.reverse_bits()) } else { (a, b) };
        SPREAD[a as usize] | SPREAD[b as usize] << 1
    }
    fn strip(&self, second: bool, y: usize, x: usize, out: &mut [u8]) {
        let row = if second { 0x1C00 } else { 0x1800 } + (y >> 3 & 31) * 32;
        let near = self.io.r[0x40] & 16 != 0;
        let mut line = [0u8; W + 16];
        let skip = x & 7;
        for k in 0..(out.len() + skip).div_ceil(8) {
            let at = row + ((x >> 3) + k & 31);
            let t = self.mem[VRAM + at];
            let a = if self.color { self.mem[VRAM + 0x2000 + at] } else { 0 };
            let tile = if near { t as usize * 16 } else { (0x1000 + t as i8 as i32 * 16) as usize } + (a as usize >> 3 & 1) * 0x2000;
            let fine = if a & 64 != 0 { 7 - (y & 7) } else { y & 7 };
            let v = self.eight(tile + fine * 2, a & 32 != 0) | ((a & 7) << 2 | a & 0x80) as u64 * 0x0101_0101_0101_0101;
            line[k * 8..k * 8 + 8].copy_from_slice(&v.to_le_bytes());
        }
        let n = out.len();
        out.copy_from_slice(&line[skip..skip + n]);
    }
    fn sprites(&self, y: usize, tall: bool, out: &mut [u8; W]) {
        let h = if tall { 16 } else { 8 };
        let (mut list, mut n) = ([0usize; 10], 0);
        for k in 0..40 { if (y + 16).wrapping_sub(self.mem[OAM + k * 4] as usize) < h { list[n] = OAM + k * 4; n += 1; if n == 10 { break; } } }
        if !self.color || self.io.r[0x6C] & 1 != 0 { list[..n].sort_by_key(|&s| self.mem[s + 1]); }
        for &s in &list[..n] {
            let (x, a) = (self.mem[s + 1] as usize, self.mem[s + 3]);
            if x == 0 || x >= W + 8 { continue; }
            let mut line = y + 16 - self.mem[s] as usize;
            if a & 64 != 0 { line = h - 1 - line; }
            let t = self.mem[s + 2] as usize & if tall { 0xFE } else { 0xFF };
            let (bank, pal) = if self.color { (a as usize >> 3 & 1, a & 7) } else { (0, a >> 4 & 1) };
            let v = self.eight(bank * 0x2000 + t * 16 + line * 2, a & 32 != 0).to_le_bytes();
            for (k, &v) in v.iter().enumerate() { let p = x + k; if v != 0 && (8..W + 8).contains(&p) && out[p - 8] == 0 { out[p - 8] = v | pal << 2 | a & 0x80; } }
        }
    }

    // ---- Native code ----
    /// Translates everything reachable before the game starts.
    fn explore(&mut self) {
        let before = self.jit.count;
        let mut todo: Vec<u32> = (0..8).map(|k| k * 8).chain((0..5).map(|k| 0x40 + k * 8)).chain([self.cpu.key]).map(|k| k | self.cpu.banks[0]).collect();
        let m: *mut Gb = self;
        while let Some(key) = todo.pop() {
            if self.jit.count - before > 60_000 { break; }
            if self.jit.known(key) || key & 0x8000 != 0 { continue; }
            unsafe { let mem = &raw mut (*m).mem as *mut u8; (*m).jit.get(key, mem, |j, a| (*m).translate(j, a, key, &mut todo)); }
        }
        self.ahead = self.jit.count - before;
    }
    fn translate(&mut self, j: &mut Jit, a: &mut Asm, key: u32, out: &mut Vec<u32>) -> (Option<u32>, u32) {
        let start = key as u16;
        let from = (key as usize >> 16 & 0x1FF) << 14 & self.rom.len() - 1;
        let fixed = start < 0x8000;
        let code = |at: u16| if fixed && (at ^ start) & 0xC000 == 0 { self.rom[from | at as usize & 0x3FFF] } else { self.peek(at) };
        let len = sm83::translate(self.bus, j, a, key, &code, fixed, out);
        if fixed { return (None, len); }
        let page = self.map.rd[start as usize >> 8];
        let place = if page != 0 { page.wrapping_add(start as usize).wrapping_sub(self.mem.as_ptr() as usize) } else if start >= 0xFF80 { HIGH + (start as usize & 255) } else { self.odd = true; return (None, len) };
        (Some(place as u32), len.min(0x1000 - (start as u32 & 0xFFF)))
    }

    // ---- Saved states ----
    /// Processor, registers and sound: everything between the marks and the memory map.
    pub fn parts(&mut self) -> &mut [u8] {
        let (from, to) = (std::mem::offset_of!(Gb, cpu), std::mem::offset_of!(Gb, map));
        // Sound: plain numbers side by side, allocated zeroed; whoever writes there puts back what was read.
        unsafe { std::slice::from_raw_parts_mut((self as *mut Gb as *mut u8).add(from), to - from) }
    }
    /// After `mem` and `parts` were put back.
    pub fn restored(&mut self) { self.remap(); self.stale = true; self.cpu.next = 0; }
    pub fn battery(&mut self) -> &mut [u8] {
        let n = if !self.battery { 0 } else if self.clock { CLOCK + 16 - KEPT } else { self.room };
        &mut self.mem[KEPT..KEPT + n]
    }
    /// Memory in the order of RetroAchievements.
    pub fn seen(&self, at: u32) -> u8 {
        let a = at as usize;
        match a {
            0xA000..0xC000 => self.mem[KEPT + a - 0xA000],
            0xD000..0xE000 => self.mem[WRAM + a - 0xC000],
            0xFF00..0xFF80 | 0xFFFF => self.io.r[a & 255],
            0..0x10000 => self.peek(at as u16),
            0x10000..0x16000 => self.mem[WRAM + 0x2000 + a - 0x10000],
            0x16000..0x34000 => self.mem[KEPT + 0x2000 + a - 0x16000],
            _ => 0,
        }
    }
}
const PERIOD: [u64; 4] = [1024, 16, 64, 256];
/// Each bit of a byte in its own byte, the highest first.
const SPREAD: [u64; 256] = { let mut t = [0; 256]; let mut k = 0; while k < 256 { let mut b = 0; while b < 8 { t[k] |= ((k as u64) >> (7 - b) & 1) << (b * 8); b += 1; } k += 1; } t };

/// What is due, then native code until the next event.
/// Raw pointers throughout: the native code changes the machine behind the compiler's back.
unsafe fn run(m: *mut Gb, out: &mut Vec<u32>) {
    let f = (*m).io.frame;
    (*m).events();
    if (*m).io.frame != f { return; }
    let turn = 8 >> (*m).io.double;
    let asked = (*m).asked();
    if asked != 0 {
        (*m).cpu.halt = 0;
        if (*m).cpu.ime == 1 {
            let n = asked.trailing_zeros();
            (*m).io.r[0x0F] &= !(1 << n);
            let back = (*m).cpu.key as u16;
            let sp = (*m).cpu.sp;
            (*m).cpu.ime = 0;
            (*m).cpu.sp = sp.wrapping_sub(2);
            (*m).cpu.cyc += 5 * turn;
            (*m).write(sp.wrapping_sub(1) as u32, (back >> 8) as u8);
            (*m).write(sp.wrapping_sub(2) as u32, back as u8);
            (*m).cpu.key = 0x40 + n * 8 | (*m).cpu.banks[0];
        }
    }
    if (*m).cpu.halt != 0 { let c = &mut (*m).cpu; if c.next > c.cyc { c.cyc += (c.next - c.cyc).next_multiple_of(turn); } return; }
    let go = |key: u32, out: &mut Vec<u32>| {
        let mem = &raw mut (*m).mem as *mut u8;
        out.clear();
        (*m).jit.run(key, mem, |j, a| (*m).translate(j, a, key, out));
        if (*m).odd { (*m).odd = false; (*m).jit.drop_key(key); }
    };
    while (*m).cpu.cyc < (*m).cpu.next {
        let (key, before) = ((*m).cpu.key, (*m).cpu.cyc);
        if (*m).cpu.ime == 2 { go(key | STEP, out); if (*m).cpu.ime == 2 { (*m).cpu.ime = 1; } return; }
        if (*m).step { go(key | STEP, out); continue; }
        go(key, out);
        // Too close to the next event for the whole block.
        if (*m).cpu.cyc == before && (*m).cpu.next > before { go((*m).cpu.key | STEP, out); }
    }
}
