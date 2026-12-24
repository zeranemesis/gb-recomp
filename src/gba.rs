//! The Game Boy Advance around its processor: memory map, registers, transfers, timers, cartridge, and the clock that drives everything.
use crate::{arm::{self, Bus, Cpu, Fetch, Map, T}, asm::Asm, bios, cheats::{self, Op, Patch}, gpu::{self, Memory, Screen, Turning}, jit::{Jit, MARKS}, music, psg::{self, Level, Psg}};
use std::alloc::{alloc_zeroed, dealloc, handle_alloc_error, Layout};

// Places in `mem`.
pub const EWRAM: usize = 0;
pub const IWRAM: usize = 0x40000;
pub const VRAM: usize = 0x48000;
pub const PAL: usize = 0x60000;
pub const OAM: usize = 0x60400;
/// What the cartridge keeps.
const KEPT: usize = 0x64000;
const MEM: usize = MARKS;
const NEVER: u64 = u64::MAX;
/// Clocks of a line, and of its visible part.
const LINE: u64 = 1232;
const EDGE: u64 = 1006;

#[repr(C)]
#[derive(Clone, Copy)]
struct Timer { start: u64, due: u64, reload: u16, control: u16, count: u16, spare: u16 }
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Channel { from: u32, to: u32, at: [u32; 2], n: u32, control: u32 }
/// Samples waiting for a timer.
#[repr(C)]
#[derive(Clone, Copy)]
struct Fifo { d: [i8; 32], head: u32, n: u32, now: i32, before: i32, at: u64, every: u64 }

/// The memory chip of the cartridge, whichever it is, and its clock.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Chip {
    flash: u8, id: u8, bank: u8, erase: u8,
    // EEPROM: bits received, their number, and what is being read.
    bits: u64, more: u64, count: u32, long: u8, reading: u8, left: u8, busy: u8, out: u64,
    // Pins of the cartridge: values, directions, readable; then the clock behind them.
    pins: [u8; 4], step: u8, command: u8, at: u8, status: u8, data: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Io { pub r: [u16; 0x200], pub frame: u64, line_at: u64, ev_at: u64, y: u32, edge: u32, timers: [Timer; 4], dma: [Channel; 4], fifo: [Fifo; 2], turning: Turning, chip: Chip }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kept { None, Sram, Flash64, Flash128, Eeprom }

#[repr(C)]
pub struct Gba {
    /// Everything the processor can write and run.
    pub mem: [u8; MEM],
    /// Must follow `mem`: where code was translated from.
    pub marks: [u8; MEM],
    pub cpu: Cpu, pub io: Io, pub psg: Psg,
    // Below: nothing that a saved state holds.
    pub map: Map,
    pub rom: Vec<u8>, bios: Vec<u8>, pub kept: Kept, clock: bool,
    pub jit: Jit, bus: Bus, pub screen: Screen, pub pcm: Vec<[i16; 2]>, level: Level,
    pub keys: u16, pub soft: bool, flush: bool, pub step: bool,
    /// Cheat codes; and the bytes of the game that they replaced.
    codes: Vec<Vec<Op>>, pub undo: Vec<(usize, u8)>,
    /// Inside `events`: a transfer to a register must not start it again.
    busy: bool,
    /// Place in `mem` of the last store that changed code.
    pub wrote: usize,
    /// Blocks translated before the game started.
    pub ahead: usize,
}

/// A machine in memory that never moves: the native code holds its addresses.
pub struct Console(*mut Gba);
unsafe impl Send for Console {}
impl std::ops::Deref for Console { type Target = Gba; fn deref(&self) -> &Gba { unsafe { &*self.0 } } }
impl std::ops::DerefMut for Console { fn deref_mut(&mut self) -> &mut Gba { unsafe { &mut *self.0 } } }
impl Drop for Console { fn drop(&mut self) { unsafe { std::ptr::drop_in_place(self.0); dealloc(self.0 as *mut u8, Layout::new::<Gba>()); } } }

/// An instruction that does not exist: the console would call its BIOS, which goes on.
pub extern "win64" fn undefined(m: &mut Gba, next: u32) { m.cpu.key = next; }

fn find(rom: &[u8], what: &[u8]) -> bool { rom.chunks(4).any(|c| c == &what[..4]) && rom.windows(what.len()).step_by(4).any(|w| w == what) }

impl Console {
    pub fn new(mut rom: Vec<u8>) -> Result<Console, String> {
        if rom.len() < 0xC0 { return Err(crate::lang::tr("FICHIER TROP PETIT", "FILE TOO SMALL").into()); }
        rom.truncate(32 << 20);
        let classic = rom[0xAC] == b'F' && rom.len() <= 4 << 20;
        let kept = if classic { Kept::Eeprom } else if find(&rom, b"EEPROM_V") { Kept::Eeprom } else if find(&rom, b"FLASH1M_V") { Kept::Flash128 } else if find(&rom, b"FLASH_V") || find(&rom, b"FLASH512_V") { Kept::Flash64 } else if find(&rom, b"SRAM_V") || find(&rom, b"SRAM_F_V") { Kept::Sram } else { Kept::None };
        let clock = find(&rom, b"SIIRTC_V");
        // The old games sold again look at their own mirror.
        if classic { while rom.len() < 4 << 20 { rom.extend_from_within(..); } rom.truncate(4 << 20); }
        let size = rom.len();
        rom.resize(size.next_multiple_of(0x8000), 0);
        // Past the end, the cartridge answers with the address itself.
        for k in (size.next_multiple_of(2)..rom.len()).step_by(2) { rom[k..k + 2].copy_from_slice(&((k / 2) as u16).to_le_bytes()); }
        let mut stub = vec![0; 0x4000];
        for (at, x) in bios::CODE.into_iter().chain((0..music::COUNT).flat_map(|k| { let at = (music::AT + k * 8) as usize; [(at, 0xEF00_0000 | (music::FIRST + k) << 16), (at + 4, 0xE12F_FF1E)] })) { stub[at..at + 4].copy_from_slice(&x.to_le_bytes()); }
        unsafe {
            let layout = Layout::new::<Gba>();
            let p = alloc_zeroed(layout) as *mut Gba;
            if p.is_null() { handle_alloc_error(layout); }
            let mut jit = Jit::new(&raw mut (*p).cpu as usize, p as usize, &raw mut (*p).map as usize, arm::KEY_AT, arm::CYC_AT, 1);
            let bus = Bus::new(&mut jit);
            (&raw mut (*p).jit).write(jit);
            (&raw mut (*p).bus).write(bus);
            (&raw mut (*p).rom).write(rom);
            (&raw mut (*p).bios).write(stub);
            (&raw mut (*p).kept).write(kept);
            (&raw mut (*p).clock).write(clock);
            (&raw mut (*p).screen).write(Screen::new());
            (&raw mut (*p).pcm).write(Vec::with_capacity(psg::ROOM));
            (&raw mut (*p).codes).write(vec![]);
            (&raw mut (*p).undo).write(vec![]);
            (&raw mut (*p).level).write(Level::default());
            let mut c = Console(p);
            c.mem[KEPT..KEPT + 0x20000].fill(0xFF);
            c.soft = true;
            c.reset();
            Ok(c)
        }
    }

    /// Runs to the next vertical blank.
    pub fn frame(&mut self) {
        self.pcm.clear();
        if !self.codes.is_empty() { let l = std::mem::take(&mut self.codes); cheats::run(&l, &mut **self); self.codes = l; }
        let f = self.io.frame;
        let mut out = vec![];
        while self.io.frame == f { unsafe { run(self.0, &mut out); } }
        self.sound();
    }
}

impl cheats::Memory for Gba {
    fn peek(&mut self, at: u32, size: u32) -> u32 { self.read(at, size) }
    fn poke(&mut self, at: u32, v: u32, size: u32) { self.write(at, v, size); }
}
impl Gba {
    /// Between two pictures: these codes, and no others.
    pub fn cheat(&mut self, ops: Vec<Vec<Op>>, patches: &[Patch]) {
        self.codes = ops;
        if self.undo.is_empty() && patches.is_empty() { return; }
        for (at, v) in std::mem::take(&mut self.undo).into_iter().rev() { self.rom[at] = v; }
        for (at, v) in patches.iter().flat_map(|p| [(p.at as usize, p.to as u8), (p.at as usize + 1, (p.to >> 8) as u8)]) {
            if at < self.rom.len() { self.undo.push((at, self.rom[at])); self.rom[at] = v; }
        }
        self.jit.flush();
        self.marks.fill(0);
        self.explore();
        self.cpu.next = 0;
    }
    /// The console is turned off and on. What the cartridge keeps stays.
    pub fn reset(&mut self) {
        self.mem[..KEPT].fill(0);
        self.cpu = Cpu::default();
        self.cpu.z = 1;
        let t = Timer { start: 0, due: NEVER, reload: 0, control: 0, count: 0, spare: 0 };
        let f = Fifo { d: [0; 32], head: 0, n: 0, now: 0, before: 0, at: 0, every: 1 };
        self.io = Io { r: [0; 0x200], frame: 0, line_at: 0, ev_at: EDGE, y: 0, edge: 0, timers: [t; 4], dma: [Channel::default(); 4], fifo: [f; 2], turning: Turning::default(), chip: Chip::default() };
        for (r, v) in [(0, 0x80), (0x20, 0x100), (0x26, 0x100), (0x30, 0x100), (0x36, 0x100), (0x88, 0x200), (0x134, 0x8000), (0x300, 1)] { self.io.r[r / 2] = v; }
        self.psg = Psg::new(true);
        self.boot();
        self.wrote = usize::MAX;
        self.cpu.key = 0x0800_0000;
        self.remap();
        self.jit.flush();
        self.marks.fill(0);
        self.explore();
    }
    pub fn source(&self) -> crate::filter::Source<'_> { self.screen.source() }
    /// Registers as the BIOS leaves them.
    pub fn boot(&mut self) {
        self.cpu.r = [0; 16];
        for (mode, sp) in [(0x13, 0x0300_7FE0), (0x12, 0x0300_7FA0), (0x1F, 0x0300_7F00)] { self.cpu.set_mode(mode); (self.cpu.r[13], self.cpu.r[14], self.cpu.spsr) = (sp, 0, 0); }
        self.cpu.waiting = 0;
        self.cpu.bios = 0xE129_F000;
    }

    // ---- Memory map ----
    /// Clocks of the cartridge as the game chose them: first access of 16 bits, and following ones, for its three mirrors.
    fn waits(&self) -> [(u32, u32); 3] {
        let w = self.io.r[0x102] as u32;
        let first = |k: u32| [4, 3, 2, 8][(w >> k & 3) as usize] + 1;
        [(first(2), if w & 16 != 0 { 2 } else { 3 }), (first(5), if w & 128 != 0 { 2 } else { 5 }), (first(8), if w & 1024 != 0 { 2 } else { 9 })]
    }
    fn remap(&mut self) {
        let host = self.mem.as_ptr() as usize;
        let rom = self.rom.as_ptr() as usize;
        let waits = self.waits();
        let ram = [4u32, 3, 2, 8][self.io.r[0x102] as usize & 3] + 1;
        for p in 0..0x2000usize {
            let at = p << 15;
            let (rd, wr) = match at >> 24 {
                2 => { let h = host + EWRAM + (at & 0x3FFFF); (h, h) }
                3 => (host + IWRAM, host + IWRAM),
                6 => { let k = at >> 15 & 3; let h = host + VRAM + if k == 3 { 2 } else { k } * 0x8000; (h, h) }
                8..=13 => { let o = at & 0x1FF_FFFF; if o < self.rom.len() && !(self.kept == Kept::Eeprom && at >> 24 == 13) { (rom + o, 0) } else { (0, 0) } }
                _ => (0, 0),
            };
            let sub = |h: usize| if h == 0 { 0 } else { h.wrapping_sub(at) };
            (self.map.rd[p], self.map.wr[p]) = (sub(rd), sub(wr));
            self.map.wr8[p] = if at >> 24 == 6 { 0 } else { sub(wr) };
            let (n16, n32, s32) = match at >> 24 {
                2 => (3, 6, 6), 5 | 6 => (1, 2, 2),
                k @ 8..=13 => { let (n, s) = waits[(k - 8) / 2]; (n, n + s, 2 * s) }
                14 | 15 => (ram, ram, ram),
                _ => (1, 1, 1),
            };
            (self.map.n16[p], self.map.n32[p], self.map.s32[p]) = (n16 as u8, n32 as u8, s32 as u8);
        }
        for p in 0x2000..arm::PAGES { (self.map.n16[p], self.map.n32[p], self.map.s32[p]) = (1, 1, 1); }
    }
    /// Four bytes of code, wherever they are.
    fn word(&self, at: u32) -> Option<u32> {
        let host = self.map.rd.get(at as usize >> 15).copied()?;
        if host != 0 { return Some(unsafe { (host.wrapping_add(at as usize & !3) as *const u32).read_unaligned() }); }
        let from = at as usize & !3;
        match at >> 24 { 0 if from < 0x4000 => Some(u32::from_le_bytes(self.bios[from..from + 4].try_into().unwrap())), _ => None }
    }
    /// Place in `mem` of an address of the palette or the sprites, which repeat too often for the map.
    fn small(at: u32) -> Option<usize> { match at >> 24 { 5 => Some(PAL + (at as usize & 0x3FF)), 7 => Some(OAM + (at as usize & 0x3FF)), _ => None } }

    /// Any address, as the processor reads it: not aligned, the bytes turn. `size`: 1, 2 or 4, plus 16 for a sign.
    pub fn read(&mut self, at: u32, size: u32) -> u32 {
        let (n, sign) = (size & 7, size & 16 != 0);
        let low = at & !(n - 1);
        let v = self.fetch(low, n);
        match (n, sign, at & (n - 1)) { (1, true, _) => v as i8 as u32, (2, true, 0) => v as i16 as u32, (2, true, _) => (v >> 8) as i8 as u32, (_, _, odd) => v.rotate_right(odd * 8) }
    }
    fn fetch(&mut self, at: u32, n: u32) -> u32 {
        let page = self.map.rd.get(at as usize >> 15).copied().unwrap_or(0);
        let plain = |p: *const u8| unsafe { match n { 1 => *p as u32, 2 => (p as *const u16).read_unaligned() as u32, _ => (p as *const u32).read_unaligned() } };
        if page != 0 { return plain(page.wrapping_add(at as usize) as *const u8); }
        if let Some(p) = Self::small(at) { return plain(&self.mem[p]); }
        match at >> 24 {
            0 if at < 0x4000 => self.cpu.bios >> ((at & 3) * 8) & if n == 4 { !0 } else { (1 << (n * 8)) - 1 },
            4 => {
                self.late();
                match n { 1 => self.register(at & !1) as u32 >> ((at & 1) * 8) & 255, 2 => self.register(at) as u32, _ => self.register(at) as u32 | (self.register(at + 2) as u32) << 16 }
            }
            13 if self.kept == Kept::Eeprom => self.eeprom_read(),
            8..=13 => { let v = at >> 1 & 0xFFFF; if n == 1 { v >> ((at & 1) * 8) & 255 } else if n == 2 { v } else { v | (v + 1 & 0xFFFF) << 16 } }
            14 | 15 => { let v = self.kept_read(at & 0xFFFF) as u32; v * match n { 1 => 1, 2 => 0x101, _ => 0x0101_0101 } }
            // Nothing there: what was last fetched stays on the bus.
            _ => { let (pc, t) = (self.cpu.key & !1, self.cpu.key & T != 0); let w = self.word(pc).unwrap_or(0); let w = if t { let h = w >> (pc & 2) * 8 & 0xFFFF; h | h << 16 } else { w }; w >> ((at & 3) * 8) & if n == 4 { !0 } else { (1 << (n * 8)) - 1 } }
        }
    }
    pub fn read32(&mut self, at: u32, first: bool) -> u32 { let p = at as usize >> 15; self.cpu.cyc += if first { self.map.n32[p] } else { self.map.s32[p] } as u64; self.fetch(at, 4) }
    pub fn write32(&mut self, at: u32, v: u32, first: bool) { let p = at as usize >> 15; self.cpu.cyc += if first { self.map.n32[p] } else { self.map.s32[p] } as u64; self.write(at, v, 4); }

    pub fn write(&mut self, at: u32, v: u32, size: u32) {
        let odd = at & (size - 1);
        let at = at - odd;
        let page = self.map.wr.get(at as usize >> 15).copied().unwrap_or(0);
        let place = if page != 0 { Some(page.wrapping_add(at as usize).wrapping_sub(self.mem.as_ptr() as usize)) } else { Self::small(at) };
        if let Some(p) = place {
            if size == 1 && p >= VRAM {
                // Single bytes go to both halves, and never to sprites.
                let sprites = if self.io.r[0] & 7 > 2 { VRAM + 0x14000 } else { VRAM + 0x10000 };
                if p >= OAM || (sprites..PAL).contains(&p) { return; }
                return self.store(p & !1, &[v as u8; 2]);
            }
            return self.store(p, &v.to_le_bytes()[..size as usize]);
        }
        match at >> 24 {
            4 => {
                self.late();
                match size { 1 => { let s = (at & 1) * 8; self.set(at & !1, (v << s) as u16, 255 << s); } 2 => self.set(at, v as u16, 0xFFFF), _ => { self.set(at, v as u16, 0xFFFF); self.set(at + 2, (v >> 16) as u16, 0xFFFF); } }
            }
            8 if self.clock && (0x0800_00C4..0x0800_00CA).contains(&at) => { self.pins(at & 0xFF, v as u8); if size == 4 { self.pins(at + 2 & 0xFF, (v >> 16) as u8); } }
            13 if self.kept == Kept::Eeprom => self.eeprom_write(v & 1),
            14 | 15 => self.kept_write((at | odd) & 0xFFFF, (v >> (odd * 8)) as u8),
            _ => {}
        }
    }
    /// Writes in `mem`, where code may have come from.
    fn store(&mut self, at: usize, d: &[u8]) { self.mem[at..at + d.len()].copy_from_slice(d); for k in at..at + d.len() { if self.marks[k] != 0 { self.rewritten(k); } } }
    pub fn fill(&mut self, at: usize, n: usize) { for k in (at..at + n).step_by(64) { self.store(k, &[0; 64]); } }
    pub fn rewritten(&mut self, at: usize) {
        if self.marks[at] != 0 && self.jit.changed(at as u32) { self.cpu.next = 0; }
        self.marks[at] = 0;
    }

    // ---- What the cartridge keeps ----
    fn kept_read(&mut self, at: u32) -> u8 {
        let c = &self.io.chip;
        match self.kept {
            Kept::Flash64 | Kept::Flash128 => {
                if c.id != 0 && at < 2 { return if self.kept == Kept::Flash64 { [0x32, 0x1B] } else { [0x62, 0x13] }[at as usize]; }
                self.mem[KEPT + (c.bank as usize) * 0x10000 + at as usize]
            }
            Kept::Eeprom => 0xFF,
            // Games that say nothing may still have some.
            _ => self.mem[KEPT + (at as usize & 0x7FFF)],
        }
    }
    fn kept_write(&mut self, at: u32, v: u8) {
        let c = &mut self.io.chip;
        match self.kept {
            Kept::Sram | Kept::None => { if self.kept == Kept::None { self.kept = Kept::Sram; } self.mem[KEPT + (at as usize & 0x7FFF)] = v; }
            Kept::Flash64 | Kept::Flash128 => {
                let place = KEPT + c.bank as usize * 0x10000;
                match (c.flash, at, v) {
                    (3, _, _) => { self.mem[place + at as usize] &= v; c.flash = 0; }
                    (4, 0, _) => { c.bank = if self.kept == Kept::Flash128 { v & 1 } else { 0 }; c.flash = 0; }
                    (0, 0x5555, 0xAA) => c.flash = 1,
                    (1, 0x2AAA, 0x55) => c.flash = 2,
                    (2, 0x5555, 0x10) if c.erase != 0 => { let all = if self.kept == Kept::Flash128 { 0x20000 } else { 0x10000 }; self.mem[KEPT..KEPT + all].fill(0xFF); (c.flash, c.erase) = (0, 0); }
                    (2, _, 0x30) if c.erase != 0 => { let s = place + (at as usize & 0xF000); self.mem[s..s + 0x1000].fill(0xFF); (c.flash, c.erase) = (0, 0); }
                    (2, 0x5555, _) => { c.flash = 0; match v { 0x80 => c.erase = 1, 0x90 => c.id = 1, 0xF0 => c.id = 0, 0xA0 => c.flash = 3, 0xB0 => c.flash = 4, _ => {} } }
                    (_, _, 0xF0) => (c.flash, c.id, c.erase) = (0, 0, 0),
                    _ => c.flash = 0,
                }
            }
            Kept::Eeprom => {}
        }
    }
    fn eeprom_write(&mut self, bit: u32) {
        let c = &mut self.io.chip;
        c.more = c.more << 1 | c.bits >> 63;
        c.bits = c.bits << 1 | bit as u64;
        c.count += 1;
        c.reading = 0;
        let wide = if c.long != 0 { 14 } else { 6 };
        // The first two bits tell what it is, once they are all there: address, data when writing, and a zero.
        let first = |n: u32| (if n > 64 { c.more >> (n - 64 - 2) } else { c.bits >> (n - 2) }) & 3;
        if c.count == wide + 3 && first(c.count) == 3 { c.out = c.bits >> 1 & (1 << wide) - 1; c.left = 68; c.reading = 1; c.count = 0; let at = KEPT + (c.out as usize & 0x3FF) * 8; c.out = u64::from_be_bytes(self.mem[at..at + 8].try_into().unwrap()); }
        else if c.count == wide + 67 && first(c.count) == 2 {
            let d = c.bits >> 1 | c.more << 63;
            let at = KEPT + ((c.more >> 1) as usize & (1 << wide) - 1 & 0x3FF) * 8;
            self.mem[at..at + 8].copy_from_slice(&d.to_be_bytes());
            c.count = 0;
        }
    }
    fn eeprom_read(&mut self) -> u32 {
        let c = &mut self.io.chip;
        if c.reading == 0 || c.left == 0 { c.count = 0; return 1; }
        c.left -= 1;
        if c.left >= 64 { 0 } else { (c.out >> c.left) as u32 & 1 }
    }
    /// The clock of the cartridge, behind three pins: clock, data, select.
    fn pins(&mut self, at: u32, v: u8) {
        let c = &mut self.io.chip;
        let old = c.pins[0];
        match at { 0xC4 => c.pins[0] = v & c.pins[1] | old & !c.pins[1], 0xC6 => c.pins[1] = v & 15, _ => c.pins[2] = v & 1 }
        if at == 0xC4 {
            let p = c.pins[0];
            if p & 4 == 0 { c.step = 0; c.at = 0; c.command = 0; }
            else if old & 1 == 0 && p & 1 != 0 {
                let bit = p >> 1 & 1;
                if c.step == 0 {
                    c.command = c.command << 1 | bit;
                    c.at += 1;
                    if c.at == 8 {
                        // Either end first.
                        let x = if c.command >> 4 == 6 { c.command } else { c.command.reverse_bits() };
                        c.at = 0;
                        c.command = x;
                        c.step = if x >> 4 != 6 { 3 } else if x & 1 != 0 { 2 } else { 1 };
                        match x >> 1 & 7 { 0 => c.status = 0, 1 => c.data[0] = c.status | 0x40 * (c.status == 0) as u8, 2 => c.data = now(), 3 => { let t = now(); c.data[..3].copy_from_slice(&t[4..7]); } _ => {} }
                    }
                } else if c.step == 1 {
                    if c.command >> 1 & 7 == 1 && c.at < 8 { let k = c.at; c.status = c.status & !(1 << k) | bit << k; }
                    c.at = c.at.saturating_add(1);
                } else if c.step == 2 {
                    let b = c.data[(c.at as usize / 8).min(7)] >> (c.at & 7) & 1;
                    c.pins[0] = p & !2 | b << 1;
                    c.at = c.at.saturating_add(1);
                }
            }
        }
        // What the game reads there is put where its code expects it.
        let c = self.io.chip;
        if c.pins[2] != 0 { for (k, v) in [(0xC4, c.pins[0]), (0xC6, c.pins[1]), (0xC8, 1)] { self.rom[k] = v; self.rom[k + 1] = 0; } }
    }

    // ---- Registers ----
    /// What was due before this access.
    fn late(&mut self) { if !self.busy && self.cpu.cyc >= self.cpu.next && self.cpu.next != 0 { self.events(); if self.io.r[0x100] & self.io.r[0x101] != 0 { self.cpu.next = 0; } } }
    fn register(&mut self, at: u32) -> u16 {
        if at & 0xFF_FFFF >= 0x400 { return if at & 0xFFFF == 0x800 { 0x20 } else { 0 }; }
        let r = at as usize & 0x3FE;
        let raw = self.io.r[r / 2];
        match r {
            0x04 => { let v = self.io.y; raw & 0xFF38 | (v >= 160 && v < 227) as u16 | (self.io.edge as u16) << 1 | ((v == raw as u32 >> 8) as u16) << 2 }
            0x06 => self.io.y as u16,
            0x08 | 0x0A => raw & 0xDFFF,
            0x48 | 0x4A => raw & 0x3F3F, 0x50 => raw & 0x3FFF, 0x52 => raw & 0x1F1F,
            0x10..=0x46 | 0x4C | 0x54 | 0xB0..=0xB8 | 0xBC..=0xC4 | 0xC8..=0xD0 | 0xD4..=0xDC | 0xA0..=0xA6 => 0,
            0x60..=0x80 => self.sound_read(r) as u16 | (self.sound_read(r + 1) as u16) << 8,
            0x84 => { self.sound(); self.psg.read(0x16) as u16 & 0x8F }
            0x90..=0x9E => { let k = r - 0x70; self.psg.read(k) as u16 | (self.psg.read(k + 1) as u16) << 8 }
            0xBA | 0xC6 | 0xD2 | 0xDE => raw & if r == 0xDE { 0xFFE0 } else { 0xF7E0 },
            0x100 | 0x104 | 0x108 | 0x10C => {
                self.cpu.timed = 1;
                let k = r >> 2 & 3;
                let now = self.cpu.cyc;
                self.catch(k, now);
                let t = &self.io.timers[k];
                if t.control & 0x80 == 0 || t.control & 4 != 0 && k > 0 { t.count } else { t.count.wrapping_add((now.saturating_sub(t.start) >> SHIFT[t.control as usize & 3]) as u16) }
            }
            0x130 => !self.keys & 0x3FF,
            0x15A | 0x206 | 0x20A => 0,
            _ => raw,
        }
    }
    fn sound_read(&mut self, r: usize) -> u8 {
        self.sound();
        match PLACE[r - 0x60] { 255 => 0, k => { let v = self.psg.read(k as usize); v & match r { 0x60 => 0x7F, 0x62 | 0x68 => 0xC0, 0x65 | 0x6D | 0x75 | 0x7D => 0x40, 0x64 | 0x6C | 0x74 | 0x72 | 0x78 => 0, 0x70 => 0xE0, 0x73 => 0xE0, 0x80 => 0x77, _ => 255 } } }
    }
    fn set(&mut self, at: u32, v: u16, mask: u16) {
        if at & 0xFF_FFFF >= 0x400 { return; }
        let r = at as usize & 0x3FE;
        let old = self.io.r[r / 2];
        let new = old & !mask | v & mask;
        match r {
            0x06 | 0x130 => return,
            0x04 => { self.io.r[2] = new & 0xFFF8; return; }
            0x28..=0x2E | 0x38..=0x3E => {
                self.io.r[r / 2] = new;
                let (k, axis) = ((r >> 4) - 2, r >> 2 & 1);
                let p = r / 2 & !1;
                self.io.turning.at[k][axis] = ((self.io.r[p] as u32 | (self.io.r[p + 1] as u32) << 16) << 4) as i32 >> 4;
                return;
            }
            0x60..=0x81 => { self.sound(); for b in 0..2 { if mask >> (b * 8) & 255 != 0 && PLACE[r - 0x60 + b] != 255 { self.psg.write(PLACE[r - 0x60 + b] as usize, (v >> (b * 8)) as u8); } } return; }
            0x82 => {
                self.sound();
                for k in 0..2 { if new >> (11 + k * 4) & 1 != 0 { let f = &mut self.io.fifo[k]; (f.n, f.head) = (0, 0); } }
                self.io.r[0x41] = new & 0x770F;
                self.plan();
                return;
            }
            0x84 => { self.sound(); self.psg.write(0x16, v as u8); return; }
            0x90..=0x9E => { self.sound(); for b in 0..2 { if mask >> (b * 8) & 255 != 0 { self.psg.write(r - 0x70 + b, (v >> (b * 8)) as u8); } } return; }
            0xA0..=0xA6 => {
                let f = &mut self.io.fifo[r >> 2 & 1];
                for b in 0..2 { if mask >> (b * 8) & 255 != 0 && f.n < 32 { f.d[(f.head + f.n) as usize & 31] = (v >> (b * 8)) as i8; f.n += 1; } }
                return;
            }
            0xBA | 0xC6 | 0xD2 | 0xDE => {
                self.io.r[r / 2] = new;
                let k = (r - 0xBA) / 12;
                if new & !old & 0x8000 != 0 {
                    let long = |p: usize| self.io.r[p / 2] as u32 | (self.io.r[p / 2 + 1] as u32) << 16;
                    let (from, to) = (long(r - 10), long(r - 6));
                    let c = &mut self.io.dma[k];
                    c.at = [from & if k == 0 { 0x07FF_FFFF } else { 0x0FFF_FFFF }, to & if k == 3 { 0x0FFF_FFFF } else { 0x07FF_FFFF }];
                    if new >> 12 & 3 == 0 { self.dma(k); }
                }
                return;
            }
            0x100..=0x10E => {
                let (k, now) = (r >> 2 & 3, self.cpu.cyc);
                self.catch(k, now);
                self.io.r[r / 2] = new;
                let t = &mut self.io.timers[k];
                if r & 2 == 0 { t.reload = new; return; }
                if t.control & 0x80 != 0 && !(t.control & 4 != 0 && k > 0) { t.count = t.count.wrapping_add((now.saturating_sub(t.start) >> SHIFT[t.control as usize & 3]) as u16); }
                if new & !t.control & 0x80 != 0 { t.count = t.reload; }
                t.control = new;
                t.start = now;
                t.due = if new & 0x80 == 0 || new & 4 != 0 && k > 0 { NEVER } else { now + ((0x10000 - t.count as u64) << SHIFT[new as usize & 3]) };
                self.plan();
                return;
            }
            0x128 => {
                self.io.r[r / 2] = new;
                // Nobody at the other end of the cable: ones come back.
                if new & 0x80 != 0 && self.io.r[0x9A] & 0x8000 == 0 {
                    if new & 0x3000 == 0x2000 { self.io.r[0x94] = new & !0x80; for k in 0x90..0x94 { self.io.r[k] = 0xFFFF; } }
                    else if new & 1 != 0 { self.io.r[0x94] = new & !0x80; self.io.r[0x90] = 0xFFFF; self.io.r[0x91] = 0xFFFF; self.io.r[0x95] = 0xFFFF; } else { return; }
                    if new & 0x4000 != 0 { self.interrupt(7); }
                }
                return;
            }
            0x132 => { self.io.r[r / 2] = new; self.pressed(); return; }
            0x200 | 0x208 => { self.io.r[r / 2] = if r == 0x208 { new & 1 } else { new & 0x3FFF }; self.cpu.next = 0; return; }
            0x202 => { self.io.r[0x101] = old & !(v & mask); self.cpu.next = 0; return; }
            0x204 => { self.io.r[0x102] = new & 0x5FFF; if new != old { self.flush = true; self.cpu.next = 0; } return; }
            0x300 => { if mask & 0xFF00 != 0 { self.cpu.halt = 1; self.cpu.next = 0; } self.io.r[0x180] |= v & 1; return; }
            _ => {}
        }
        self.io.r[r / 2] = new;
    }
    fn interrupt(&mut self, n: u32) { self.io.r[0x101] |= 1 << n; self.cpu.next = 0; }
    fn pressed(&mut self) {
        let c = self.io.r[0x99];
        if c & 0x4000 == 0 { return; }
        let (want, have) = (c & 0x3FF, self.keys & 0x3FF);
        if if c & 0x8000 != 0 { want != 0 && have & want == want } else { have & want != 0 } { self.interrupt(12); }
    }

    // ---- Transfers ----
    /// `n` pieces of `size` bytes; the addresses move by `df` and `dt`.
    pub fn transfer(&mut self, mut from: u32, mut to: u32, n: u32, size: u32, df: i32, dt: i32) {
        let bytes = n as usize * size as usize;
        let end = |at: u32| at as usize + bytes;
        let page = |m: &[usize], at: u32| m.get(at as usize >> 15).copied().unwrap_or(0);
        // One piece of plain memory to another: at once.
        if df == size as i32 && dt == size as i32 && n > 0 && from as usize >> 15 == (end(from) - 1) >> 15 && to as usize >> 15 == (end(to) - 1) >> 15 && page(&self.map.rd, from) != 0 && page(&self.map.wr, to) != 0 {
            let p = page(&self.map.wr, to).wrapping_add(to as usize).wrapping_sub(self.mem.as_ptr() as usize);
            let s = page(&self.map.rd, from).wrapping_add(from as usize);
            // Overlapping forwards repeats the beginning: left to the loop below.
            let own = s.wrapping_sub(self.mem.as_ptr() as usize);
            if !(own < p && p < own.wrapping_add(bytes)) {
                unsafe { std::ptr::copy(s as *const u8, self.mem.as_mut_ptr().add(p), bytes); }
                if self.marks[p..p + bytes].iter().any(|&m| m != 0) { for k in p..p + bytes { if self.marks[k] != 0 { self.rewritten(k); } } }
                return;
            }
        }
        for _ in 0..n {
            let v = self.fetch(from, size);
            self.write(to, v, size);
            from = from.wrapping_add(df as u32);
            to = to.wrapping_add(dt as u32);
        }
    }
    fn dma(&mut self, k: usize) {
        let r = 0xB0 / 2 + k * 6;
        let control = self.io.r[r + 5];
        let special = control >> 12 & 3 == 3;
        let sound = special && (k == 1 || k == 2);
        let size = if sound || control & 0x400 != 0 { 4 } else { 2 };
        let count = self.io.r[r + 4] as u32 & if k == 3 { 0xFFFF } else { 0x3FFF };
        let n = if sound { 4 } else if count == 0 { if k == 3 { 0x10000 } else { 0x4000 } } else { count };
        let step = |c: u16| match c & 3 { 0 | 3 => size as i32, 1 => -(size as i32), _ => 0 };
        let (df, dt) = (step(control >> 7), if sound { 0 } else { step(control >> 5) });
        let [from, to] = self.io.dma[k].at.map(|a| a & !(size - 1));
        // The length of a request tells how large the memory is.
        if self.kept == Kept::Eeprom && k == 3 { if to >> 24 == 13 { self.io.chip.long = matches!(n, 17 | 81) as u8; self.io.chip.count = 0; } }
        self.transfer(from, to, n, size, df, dt);
        let c = &mut self.io.dma[k];
        c.at = [from.wrapping_add((df * n as i32) as u32), to.wrapping_add((dt * n as i32) as u32)];
        let time = |m: &Map, at: u32| { let p = (at as usize >> 15).min(0x1FFF); if size == 4 { (m.n32[p] as u64, m.s32[p] as u64) } else { (m.n16[p] as u64, if at >> 27 == 1 { m.s32[p] as u64 / 2 } else { m.n16[p] as u64 }) } };
        let ((a, b), (x, y)) = (time(&self.map, from), time(&self.map, to));
        self.cpu.cyc += 2 + a + x + (n as u64 - 1) * (b + y);
        if control & 0x200 == 0 || control >> 12 & 3 == 0 { self.io.r[r + 5] &= 0x7FFF; }
        else if control >> 5 & 3 == 3 && !sound { let long = self.io.r[r + 2] as u32 | (self.io.r[r + 3] as u32) << 16; self.io.dma[k].at[1] = long & 0x0FFF_FFFF; }
        if control & 0x4000 != 0 { self.interrupt(8 + k as u32); }
    }
    /// Starts the transfers that waited for this: 1 for the vertical blank, 2 for the horizontal one.
    fn dma_when(&mut self, when: u16) { for k in 0..4 { let c = self.io.r[0xBA / 2 + k * 6]; if c & 0x8000 != 0 && c >> 12 & 3 == when { self.dma(k); } } }

    // ---- Timers and sound ----
    /// Brings timer `k` to clock `now`: it may have started again several times.
    fn catch(&mut self, k: usize, now: u64) {
        let t = &mut self.io.timers[k];
        if now < t.due { return; }
        let period = (0x10000 - t.reload as u64) << SHIFT[t.control as usize & 3];
        let n = 1 + (now - t.due) / period;
        t.start = t.due + (n - 1) * period;
        t.due = t.start + period;
        t.count = t.reload;
        let at = t.start;
        self.around(k, n, at);
    }
    /// Timer `k` started again `n` times, last at clock `at`.
    fn around(&mut self, k: usize, n: u64, at: u64) {
        let t = self.io.timers[k];
        if t.control & 0x40 != 0 { self.interrupt(3 + k as u32); }
        if k < 2 && self.psg.on != 0 {
            let c = self.io.r[0x41];
            for f in 0..2 {
                if c >> (8 + f * 4) & 3 == 0 || (c >> (10 + f * 4) & 1) as usize != k { continue; }
                self.sound_to(at);
                let q = &mut self.io.fifo[f];
                (q.before, q.every, q.at) = (q.now, (at - q.at).max(1), at);
                if q.n > 0 { q.now = q.d[q.head as usize & 31] as i32; q.head += 1; q.n -= 1; }
                if q.n <= 16 { for d in 1..3 { let r = self.io.r[0xBA / 2 + d * 6]; if r & 0x8000 != 0 && r >> 12 & 3 == 3 && self.io.dma[d].at[1] & 0xFF == 0xA0 + 4 * f as u32 { self.dma(d); break; } } }
            }
        }
        if k < 3 {
            let u = &mut self.io.timers[k + 1];
            if u.control & 0x84 == 0x84 {
                let sum = u.count as u64 + n;
                if sum < 0x10000 { u.count = sum as u16; } else { let room = 0x10000 - u.reload as u64; let over = sum - 0x10000; u.count = u.reload + (over % room) as u16; self.around(k + 1, 1 + over / room, at); }
            }
        }
    }
    /// Does anything happen when timer `k` starts again?
    fn matters(&self, k: usize) -> bool {
        let c = self.io.r[0x41];
        self.io.timers[k].control & 0x40 != 0 || k < 3 && self.io.timers[k + 1].control & 0x84 == 0x84 || k < 2 && (0..2).any(|f| c >> (8 + f * 4) & 3 != 0 && (c >> (10 + f * 4) & 1) as usize == k)
    }
    fn sound(&mut self) { let now = self.cpu.cyc; self.sound_to(now); }
    fn sound_to(&mut self, now: u64) {
        let (c, soft) = (self.io.r[0x41] as i32, self.soft);
        let fifo = self.io.fifo;
        let (pcm, level) = (&mut self.pcm, &mut self.level);
        let shift = 2 - (c & 3).min(2);
        let mut at = self.psg.time() / 64 * 256;
        self.psg.run(now / 4, |psg| {
            at += 256;
            let mut s = psg.map(|v| (v * 2 / 64) as f32 / (1 << shift) as f32);
            for (k, f) in fifo.iter().enumerate() {
                // Between two samples: a straight line rather than a step.
                let v = if soft { let t = (at.saturating_sub(f.at) as f32 / f.every as f32).min(1.0); f.before as f32 + (f.now - f.before) as f32 * t } else { f.now as f32 } * if c >> (2 + k) & 1 != 0 { 4.0 } else { 2.0 };
                if c >> (9 + k * 4) & 1 != 0 { s[0] += v; }
                if c >> (8 + k * 4) & 1 != 0 { s[1] += v; }
            }
            if pcm.len() < psg::ROOM { pcm.push([level.take(0, s[0] * 28.0), level.take(1, s[1] * 28.0)]); }
        });
    }

    // ---- Time ----
    /// Was the last code changed among the two instructions from `next` on? Then the block goes on as it was.
    pub fn already_read(&mut self, next: u32) -> bool {
        let at = std::mem::replace(&mut self.wrote, usize::MAX);
        let (pc, size) = if next & T != 0 { (next & !1, 4) } else { (next, 8) };
        let host = self.map.rd.get(pc as usize >> 15).copied().unwrap_or(0);
        let from = host.wrapping_add(pc as usize).wrapping_sub(self.mem.as_ptr() as usize);
        let hit = host != 0 && at.wrapping_sub(from) < size;
        if hit { self.plan(); }
        hit
    }
    fn plan(&mut self) {
        let mut next = self.io.ev_at;
        for k in 0..4 { if self.matters(k) { next = next.min(self.io.timers[k].due); } }
        self.cpu.next = next;
    }
    /// Everything due by now, then the time of what comes next.
    fn events(&mut self) {
        self.busy = true;
        loop {
            let now = self.cpu.cyc;
            for k in 0..4 { if self.io.timers[k].due <= now && self.matters(k) { self.catch(k, now); } }
            if self.io.ev_at > now { break; }
            let y = self.io.y;
            if self.io.edge == 0 {
                self.io.edge = 1;
                self.io.ev_at = self.io.line_at + LINE;
                if y < 160 {
                    let (vram, rest) = self.mem[VRAM..].split_at(PAL - VRAM);
                    gpu::line(&Memory { vram, pal: &rest[..0x400], oam: &rest[0x400..0x800], io: &self.io.r }, &mut self.io.turning, y as usize, &mut self.screen);
                    for k in 0..2 { for a in 0..2 { self.io.turning.at[k][a] += self.io.r[0x11 + k * 8 + a * 2] as i16 as i32; } }
                    self.dma_when(2);
                }
                if self.io.r[2] & 16 != 0 { self.interrupt(1); }
                // The camera of the transfers: one line at a time.
                if (2..162).contains(&y) && self.io.r[0xDE / 2] >> 12 == 0xB { self.dma(3); if y == 161 { self.io.r[0xDE / 2] &= 0x7FFF; } }
                continue;
            }
            self.io.edge = 0;
            self.io.line_at += LINE;
            self.io.ev_at = self.io.line_at + EDGE;
            self.io.y = (y + 1) % 228;
            let y = self.io.y;
            if y == 160 {
                self.io.frame += 1;
                for k in 0..2 { for a in 0..2 { let p = 0x14 + k * 8 + a * 2; self.io.turning.at[k][a] = ((self.io.r[p] as u32 | (self.io.r[p + 1] as u32) << 16) << 4) as i32 >> 4; } }
                if self.io.r[2] & 8 != 0 { self.interrupt(0); }
                self.pressed();
                self.dma_when(1);
            }
            if self.io.r[2] & 32 != 0 && y == self.io.r[2] as u32 >> 8 { self.interrupt(2); }
        }
        self.busy = false;
        self.plan();
    }

    /// Translates everything reachable before the game starts.
    fn explore(&mut self) {
        let before = self.jit.count;
        let mut todo = vec![self.cpu.key, 0x0800_0000, 0x18, 0x138];
        let m: *mut Gba = self;
        // Numbers taken for addresses are wrong now and then: the limit keeps a bad guess from filling the memory.
        while let Some(key) = todo.pop() {
            if self.jit.count - before > 60_000 { break; }
            if self.jit.known(key) || !(key < 0x4000 || key >> 25 == 4 && (key as usize & 0x1FF_FFFF) < self.rom.len()) { continue; }
            unsafe { let mem = &raw mut (*m).mem as *mut u8; (*m).jit.get(key, mem, |j, a| (*m).translate(j, a, key, &mut todo)); }
        }
        self.ahead = self.jit.count - before;
    }
    fn translate(&mut self, j: &mut Jit, a: &mut Asm, key: u32, out: &mut Vec<u32>) -> (Option<u32>, u32) {
        let pc = if key & T != 0 { key & !1 } else { key & !3 };
        let host = self.map.rd.get(pc as usize >> 15).copied().unwrap_or(0);
        let place = host.wrapping_add(pc as usize).wrapping_sub(self.mem.as_ptr() as usize);
        let t = key & T != 0;
        let fetch = match pc >> 24 {
            2 => { let c = if t { 3 } else { 6 }; Fetch { s: c, n: c, ahead: false } }
            5 | 6 => { let c = if t { 1 } else { 2 }; Fetch { s: c, n: c, ahead: false } }
            k @ 8..=13 => { let (n, s) = self.waits()[(k as usize - 8) / 2]; let ahead = self.io.r[0x102] & 0x4000 != 0; if t { Fetch { s, n, ahead } } else { Fetch { s: 2 * s, n: n + s, ahead } } }
            _ => Fetch { s: 1, n: 1, ahead: false },
        };
        let len = arm::translate(self.bus, j, a, key, &|at| self.word(at), matches!(pc >> 24, 8..=13), fetch, out);
        // Up to the end of the memory it comes from.
        if host != 0 && place < MEM { (Some(place as u32), len.min(0x8000 - (pc & 0x7FFF))) } else { (None, len) }
    }

    // ---- Saved states ----
    /// Processor, registers and sound: everything between the marks and the memory map.
    pub fn parts(&mut self) -> &mut [u8] {
        let (from, to) = (std::mem::offset_of!(Gba, cpu), std::mem::offset_of!(Gba, map));
        // Sound: plain numbers side by side, allocated zeroed; whoever writes there puts back what was read.
        unsafe { std::slice::from_raw_parts_mut((self as *mut Gba as *mut u8).add(from), to - from) }
    }
    /// After `mem` and `parts` were put back.
    pub fn restored(&mut self, waits: u16) { if self.io.r[0x102] != waits { self.flush = true; } self.cpu.next = 0; }
    pub fn waitcnt(&self) -> u16 { self.io.r[0x102] }
    pub fn battery(&mut self) -> &mut [u8] {
        let n = match self.kept { Kept::None => 0, Kept::Sram => 0x8000, Kept::Flash64 => 0x10000, Kept::Flash128 => 0x20000, Kept::Eeprom => 0x2000 };
        &mut self.mem[KEPT..KEPT + n]
    }
    /// Memory in the order of RetroAchievements.
    pub fn seen(&self, at: u32) -> u8 { let at = at as usize; match at { 0..0x8000 => self.mem[IWRAM + at], 0x8000..0x48000 => self.mem[EWRAM + at - 0x8000], 0x48000..0x58000 => self.mem[KEPT + at - 0x48000], 0x0400_0000.. => (self.io.r[at >> 1 & 0x1FF] >> ((at & 1) * 8)) as u8, _ => 0 } }
}
const SHIFT: [u32; 4] = [0, 6, 8, 10];
/// Registers of the voices, from 0x60: their place in the first Game Boy.
const PLACE: [u8; 0x22] = { let mut t = [255; 0x22]; let p = [(0, 0), (2, 1), (3, 2), (4, 3), (5, 4), (8, 6), (9, 7), (0xC, 8), (0xD, 9), (0x10, 10), (0x12, 11), (0x13, 12), (0x14, 13), (0x15, 14), (0x18, 0x10), (0x19, 0x11), (0x1C, 0x12), (0x1D, 0x13), (0x20, 0x14), (0x21, 0x15)]; let mut k = 0; while k < p.len() { t[p[k].0] = p[k].1; k += 1; } t };

fn digits(v: u64) -> u8 { (v / 10 * 16 + v % 10) as u8 }
/// Year, month, day, day of the week, hours, minutes, seconds, on this computer.
pub fn now() -> [u8; 8] {
    let (y, mo, d, w, h, mi, s) = crate::local_time();
    [digits(y % 100), digits(mo), digits(d), digits(w), digits(h), digits(mi), digits(s), 0]
}

/// What is due, then native code until the next event.
/// Raw pointers throughout: the native code changes the machine behind the compiler's back.
unsafe fn run(m: *mut Gba, out: &mut Vec<u32>) {
    let f = (*m).io.frame;
    (*m).events();
    if (*m).io.frame != f { return; }
    if (*m).flush { (*m).flush = false; (*m).remap(); (*m).jit.flush(); (*m).marks.fill(0); (*m).explore(); }
    let asked = (*m).io.r[0x100] & (*m).io.r[0x101];
    if asked != 0 {
        (*m).cpu.halt = 0;
        if (*m).io.r[0x104] != 0 && (*m).cpu.mode & 0x80 == 0 {
            let (status, back) = ((*m).cpu.cpsr(), ((*m).cpu.key & !1) + 4);
            (*m).cpu.set_mode(0x92);
            ((*m).cpu.spsr, (*m).cpu.r[14], (*m).cpu.key) = (status, back, 0x18);
            (*m).cpu.cyc += 3;
            (*m).cpu.bios = 0xE25E_F004;
        }
    }
    if (*m).cpu.halt != 0 { (*m).cpu.cyc = (*m).cpu.cyc.max((*m).cpu.next); return; }
    while (*m).cpu.cyc < (*m).cpu.next {
        let key = (*m).cpu.key;
        let mem = &raw mut (*m).mem as *mut u8;
        out.clear();
        (*m).jit.run(key, mem, |j, a| (*m).translate(j, a, key, out));
    }
}
