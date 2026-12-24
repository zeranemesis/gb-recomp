//! Native code in memory: where it lives, how blocks find each other, and what happens when the game rewrites its own code.
//! Nothing is ever written to disk, and no instruction of a game is ever interpreted.
use crate::asm::*;
use std::{collections::HashMap, sync::atomic::{AtomicUsize, Ordering::Relaxed}};

/// Distance from a byte of the memory of a console to its mark: 1 where code was translated from.
pub const MARKS: usize = 0x88000;
const CODE: usize = 48 << 20;
const SLOTS: usize = 1 << 17;
const LOOK: usize = 1 << 14;

#[cfg(windows)]
unsafe fn executable(size: usize) -> *mut u8 {
    #[link(name = "kernel32")]
    extern "system" { fn VirtualAlloc(at: usize, size: usize, kind: u32, how: u32) -> *mut u8; }
    VirtualAlloc(0, size, 0x3000, 0x40)
}
#[cfg(windows)]
unsafe fn give_back(p: *mut u8, _: usize) {
    #[link(name = "kernel32")]
    extern "system" { fn VirtualFree(at: *mut u8, size: usize, kind: u32) -> i32; }
    VirtualFree(p, 0, 0x8000);
}
#[cfg(not(windows))]
unsafe fn executable(size: usize) -> *mut u8 {
    extern "C" { fn mmap(at: usize, size: usize, how: i32, flags: i32, fd: i32, off: i64) -> *mut u8; }
    mmap(0, size, 7, 0x22, -1, 0)
}
#[cfg(not(windows))]
unsafe fn give_back(p: *mut u8, size: usize) { extern "C" { fn munmap(at: *mut u8, size: usize) -> i32; } munmap(p, size); }

/// The code that ran last and where its key is: for the report of a crash.
static CODE_AT: AtomicUsize = AtomicUsize::new(0);
static KEY_AT: AtomicUsize = AtomicUsize::new(0);
/// How far in the native code of the game, if it is there.
pub fn within(at: usize) -> Option<usize> { at.checked_sub(CODE_AT.load(Relaxed)).filter(|&k| k < CODE && CODE_AT.load(Relaxed) != 0) }
/// The block being run, or the next one.
pub fn key() -> Option<u32> { let at = KEY_AT.load(Relaxed); (at != 0).then(|| unsafe { (at as *const u32).read() }) }
/// Fills the native code with an instruction that does not exist.
#[cfg(test)]
pub fn ruin(_: &mut crate::console::Console) { let at = CODE_AT.load(Relaxed) as *mut u8; for k in (0..1 << 16).step_by(2) { unsafe { at.add(k).cast::<u16>().write(0x0B0F); } } }

/// Keys are addresses: one multiplication spreads them enough.
#[derive(Default, Clone, Copy)]
pub struct Mix(u64);
impl std::hash::Hasher for Mix {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, b: &[u8]) { for &b in b { self.write_u32(b as u32); } }
    fn write_u32(&mut self, v: u32) { self.0 = (self.0 ^ v as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29); }
}
type Map<V> = HashMap<u32, V, std::hash::BuildHasherDefault<Mix>>;

/// Code translated from memory the game can write: valid as long as nothing changes there.
struct Loose { key: u32, at: u32, len: u32, live: bool }

pub struct Jit {
    code: *mut u8, pos: usize, key_at: usize,
    /// End of the shared routines: what `flush` keeps.
    floor: usize,
    slots: Vec<usize>, map: Map<u32>, look: Vec<[u64; 2]>,
    loose: Vec<Loose>, near: Map<Vec<u32>>,
    /// Earlier versions of rewritten code: it often comes back.
    old: Map<Vec<(Vec<u8>, usize)>>,
    /// Where a store returns to in the native code, and the key to go on from there if it must leave. In order.
    back: Vec<(u32, u32)>,
    /// Leaves with the key following the call; leaves; jumps to the key in EAX.
    pub leave: usize, pub exit: usize, pub indirect: usize,
    enter: Option<extern "win64" fn(usize)>,
    pub count: usize, pub bytes: usize,
    /// Every block goes back to Rust: to follow a game.
    pub lone: bool,
    /// Its own bit in the marks: several processors may run code from the same memory.
    bit: u8,
}

impl Jit {
    /// `state`: RBX in the blocks, with the key at `key` and the clock at `cyc`. `machine`: RBP. `map`: R13.
    pub fn new(state: usize, machine: usize, map: usize, key: i32, cyc: i32, bit: u8) -> Jit {
        let code = unsafe { executable(CODE) };
        assert!(!code.is_null() && code as isize != -1, "memoire executable refusee par le systeme");
        let mut j = Jit { code, pos: 0, key_at: state + key as usize, floor: 0, slots: Vec::with_capacity(SLOTS), map: Map::default(), look: vec![[u64::MAX, 0]; LOOK], loose: vec![], near: Map::default(), old: Map::default(), back: vec![],
            leave: 0, exit: 0, indirect: 0, enter: None, count: 0, bytes: 0, lone: false, bit };
        const KEPT: [u8; 8] = [RBX, RBP, RSI, RDI, R12, R13, R14, R15];
        let mut a = Asm::new(code as usize);
        let enter = a.here();
        for r in KEPT { a.push(r); }
        // Eight registers and the return address: 8 more bytes align the stack. The 32 bytes of room are for Rust functions.
        a.alui(SUB, 8, R(RSP), 40);
        a.mov64(RBX, state); a.mov64(RBP, machine); a.mov64(R13, map); a.mov64(R15, j.slots.as_ptr() as usize);
        a.ld(8, R12, At(RBX, cyc));
        a.jmp_m(R(RCX));
        j.leave = a.here();
        a.pop(RAX);
        a.ld(4, RAX, At(RAX, 0));
        a.st(4, At(RBX, key), RAX);
        j.exit = a.here();
        a.st(8, At(RBX, cyc), R12);
        a.alui(ADD, 8, R(RSP), 40);
        for r in KEPT.iter().rev() { a.pop(*r); }
        a.ret();
        j.indirect = a.here();
        a.st(4, At(RBX, key), RAX);
        a.mov(4, RCX, RAX); a.sh(SHR, 4, R(RCX), 13); a.alu(XOR, 4, RCX, R(RAX)); a.alui(AND, 4, R(RCX), LOOK as u32 - 1);
        a.sh(SHL, 4, R(RCX), 4);
        a.mov64(RDX, j.look.as_ptr() as usize);
        a.alu(CMP, 8, RAX, Ix(RDX, RCX, 0, 0));
        a.jcc_to(NZ, j.exit);
        a.jmp_m(Ix(RDX, RCX, 0, 8));
        j.write(&a.buf);
        j.enter = Some(unsafe { std::mem::transmute::<usize, extern "win64" fn(usize)>(enter) });
        j.floor = j.pos;
        j
    }
    /// Adds a routine shared by the blocks, kept for good.
    pub fn shared(&mut self, f: impl FnOnce(&mut Asm)) -> usize {
        let mut a = Asm::new(self.here());
        f(&mut a);
        let at = self.write(&a.buf);
        self.floor = self.pos;
        at
    }
    fn here(&self) -> usize { self.code as usize + self.pos }
    fn write(&mut self, b: &[u8]) -> usize {
        assert!(self.pos + b.len() <= CODE);
        let at = self.here();
        unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), at as *mut u8, b.len()); }
        self.pos += b.len();
        at
    }
    fn full(&self) -> bool { self.pos + (1 << 20) > CODE || self.slots.len() + 4096 > SLOTS || self.loose.len() > 1 << 20 }
    /// Forgets every block. Never call it from a function that a block called.
    pub fn flush(&mut self) {
        self.pos = self.floor;
        self.slots.clear(); self.map.clear(); self.loose.clear(); self.near.clear(); self.old.clear(); self.back.clear();
        self.look.fill([u64::MAX, 0]);
    }

    fn slot(&mut self, key: u32) -> usize {
        let (n, exit) = (self.slots.len(), self.exit);
        let s = *self.map.entry(key).or_insert(n as u32) as usize;
        if s == n { self.slots.push(exit); }
        s
    }
    /// `at`: end of a call that may leave, with `key` to go on.
    pub fn may_leave(&mut self, at: usize, key: u32) { self.back.push(((at - self.code as usize) as u32, key)); }
    /// The key given to `may_leave`.
    pub fn resume(&self, at: usize) -> u32 { let at = (at - self.code as usize) as u32; self.back[self.back.partition_point(|b| b.0 < at)].1 }
    /// Goes on with the block of `key`, or leaves if there is none yet.
    pub fn link(&mut self, a: &mut Asm, state_key: i32, key: u32) {
        let s = self.slot(key);
        a.sti(4, At(RBX, state_key), key);
        if self.lone { let e = self.exit; return a.jmp_to(e); }
        a.jmp_m(At(R15, s as i32 * 8));
    }
    pub fn known(&self, key: u32) -> bool { self.map.get(&key).is_some_and(|&s| self.slots[s as usize] != self.exit) }

    /// Runs from `key` until a block leaves. `make` translates what is missing: it returns the length of the original,
    /// and, for code in `mem`, its place there.
    /// # Safety
    /// `mem` must be the memory of the console, marks included.
    pub unsafe fn run(&mut self, key: u32, mem: *mut u8, make: impl FnOnce(&mut Jit, &mut Asm) -> (Option<u32>, u32)) {
        let entry = self.get(key, mem, make);
        CODE_AT.store(self.code as usize, Relaxed);
        KEY_AT.store(self.key_at, Relaxed);
        self.enter.unwrap_unchecked()(entry);
    }
    /// # Safety
    /// As for `run`.
    pub unsafe fn get(&mut self, key: u32, mem: *mut u8, make: impl FnOnce(&mut Jit, &mut Asm) -> (Option<u32>, u32)) -> usize {
        if let Some(&s) = self.map.get(&key) {
            let e = self.slots[s as usize];
            if e != self.exit { self.remember(key, e); return e; }
        }
        // The same bytes as before at the same place?
        if let Some(v) = self.old.get(&key) {
            let found = v.iter().find(|(b, _)| { let at = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize; std::slice::from_raw_parts(mem.add(at), b.len() - 4) == &b[4..] });
            if let Some((b, e)) = found {
                let (at, len, e) = (u32::from_le_bytes([b[0], b[1], b[2], b[3]]), b.len() as u32 - 4, *e);
                self.watch(key, at, len, mem);
                self.install(key, e);
                return e;
            }
        }
        if self.full() { self.flush(); for k in 0..MARKS { *mem.add(MARKS + k) &= !self.bit; } }
        let mut a = Asm::new(self.here());
        let (at, len) = make(self, &mut a);
        let e = self.write(&a.buf);
        self.count += 1;
        self.bytes += len as usize;
        if let Some(at) = at {
            self.watch(key, at, len, mem);
            let mut b = at.to_le_bytes().to_vec();
            b.extend_from_slice(std::slice::from_raw_parts(mem.add(at as usize), len as usize));
            let v = self.old.entry(key).or_default();
            // shortcut: 16 versions kept for each address, raise it if a game cycles through more.
            if v.len() >= 16 { v.remove(0); }
            v.push((b, e));
        }
        self.install(key, e);
        e
    }
    fn install(&mut self, key: u32, e: usize) { let s = self.slot(key); self.slots[s] = e; self.remember(key, e); }
    fn remember(&mut self, key: u32, e: usize) { self.look[rank(key)] = [key as u64, e as u64]; }
    unsafe fn watch(&mut self, key: u32, at: u32, len: u32, mem: *mut u8) {
        for k in 0..len as usize { *mem.add(MARKS + at as usize + k) |= self.bit; }
        let id = self.loose.len() as u32;
        self.loose.push(Loose { key, at, len, live: true });
        for c in at >> 6..=(at + len - 1) >> 6 { self.near.entry(c).or_default().push(id); }
    }
    /// The byte at `at` changed: the blocks made from it are out of date. False if there was none.
    pub fn changed(&mut self, at: u32) -> bool {
        let Some(v) = self.near.get_mut(&(at >> 6)) else { return false };
        let mut hit = false;
        let mut k = 0;
        while k < v.len() {
            let l = &mut self.loose[v[k] as usize];
            if l.live && !(l.at..l.at + l.len).contains(&at) { k += 1; continue; }
            if l.live {
                l.live = false;
                hit = true;
                self.slots[self.map[&l.key] as usize] = self.exit;
                let r = &mut self.look[rank(l.key)];
                if r[0] == l.key as u64 { *r = [u64::MAX, 0]; }
            }
            v.swap_remove(k);
        }
        hit
    }
    /// Forgets one block: it came from a place that may read otherwise next time.
    pub fn drop_key(&mut self, key: u32) { if let Some(&s) = self.map.get(&key) { self.slots[s as usize] = self.exit; self.look[rank(key)] = [u64::MAX, 0]; } }
}
impl Drop for Jit { fn drop(&mut self) { if CODE_AT.load(Relaxed) == self.code as usize { CODE_AT.store(0, Relaxed); KEY_AT.store(0, Relaxed); } unsafe { give_back(self.code, CODE); } } }

fn rank(key: u32) -> usize { ((key >> 13 ^ key) as usize) & (LOOK - 1) }
