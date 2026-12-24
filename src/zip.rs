//! Finds games and reads them in memory: files, zips, and zips inside a zip. Nothing is ever extracted to the disk.
use crate::lang::{tr, trf};
use std::{fs::File, io::{Cursor, Read, Seek, SeekFrom}, path::{Path, PathBuf}};

#[derive(Clone, PartialEq, Debug)]
pub enum Place { File(PathBuf), Packed { archive: PathBuf, at: u64, packed: u64, size: u64, method: u16 } }
#[derive(Clone, PartialEq, Debug)]
/// `kind`: number in `KINDS`. `patch`: the mod to play it with.
pub struct Entry { pub name: String, pub kind: u8, pub place: Place, pub patch: Option<PathBuf> }
impl Entry {
    /// Two consoles may have a game of the same name: their saves must not meet.
    /// Nor those of a game and of its mods.
    pub fn id(&self) -> String { format!("{}{}.{}", self.name, self.mod_name().map_or(String::new(), |m| format!(" + {m}")), KINDS[self.kind as usize].to_lowercase()) }
    pub fn mod_name(&self) -> Option<String> { Some(self.patch.as_ref()?.file_stem()?.to_string_lossy().into()) }
    /// The file it comes from, game or archive.
    pub fn file(&self) -> &Path { let (Place::File(p) | Place::Packed { archive: p, .. }) = &self.place; p }
    /// The game, with its mod.
    pub fn read(&self) -> Result<Vec<u8>, String> {
        let rom = self.place.read()?;
        match &self.patch { None => Ok(rom), Some(p) => crate::mods::apply(&rom, &std::fs::read(p).map_err(|e| trf!("LECTURE IMPOSSIBLE\n{e}", "CANNOT READ\n{e}"))?) }
    }
}
#[derive(Default, Clone)]
pub struct Library { pub games: Vec<Entry> }

pub const KINDS: [&str; 3] = ["GB", "GBC", "GBA"];
const GAMES: [&str; 3] = ["gb", "gbc", "gba"];
/// Larger than any cartridge.
const MOST: u64 = 64 << 20;

fn split(name: &str) -> (&str, String) { name.rsplit_once('.').map_or((name, String::new()), |(n, e)| (n, e.to_ascii_lowercase())) }
/// An archive in an archive is only opened to play: its console is told by the names around it.
fn guess(names: &str) -> u8 { let n = names.to_ascii_lowercase(); if n.contains("gba") || n.contains("advance") { 2 } else if n.contains("gbc") || n.contains("color") { 1 } else { 0 } }

impl Library {
    /// Looks into `dir`, the folders below it, and their archives; or into one archive.
    pub fn scan(dir: &Path) -> Library {
        let mut l = Library::default();
        if dir.is_file() { l.archive(dir, &dir.file_stem().unwrap_or_default().to_string_lossy()); } else { l.folder(dir, 0); }
        l.games.sort_by_cached_key(|g| (g.name.to_lowercase(), g.kind));
        // The same game in a file and in an archive: the file wins, it came first.
        l.games.dedup_by(|b, a| a.name == b.name && a.kind == b.kind);
        l
    }
    fn folder(&mut self, dir: &Path, deep: u32) {
        let mut all: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        // Files before archives, archives before folders.
        all.sort_by_cached_key(|p| (p.is_dir(), p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"))));
        for p in all {
            let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if p.is_dir() { if deep < 4 && !name.starts_with('.') { self.folder(&p, deep + 1); } continue; }
            let (stem, kind) = split(&name);
            if kind == "zip" { self.archive(&p, stem); } else { self.add(stem, &kind, Place::File(p.clone())); }
        }
    }
    fn archive(&mut self, p: &Path, stem: &str) {
        let Some(list) = File::open(p).ok().and_then(|mut f| list(&mut f)) else { return };
        // One game: it takes the name of its archive, which people choose.
        let one = list.iter().filter(|e| GAMES.contains(&split(&e.0).1.as_str())).count() == 1;
        for (inside, at, packed, size, method) in list { let (n, k) = split(&inside); self.add(if one { stem } else { n }, &k, Place::Packed { archive: p.into(), at, packed, size, method }); }
    }
    fn add(&mut self, stem: &str, kind: &str, place: Place) {
        let name = stem.rsplit(['/', '\\']).next().unwrap_or(stem).to_string();
        let kind = match GAMES.iter().position(|&g| g == kind) {
            Some(k) => k as u8,
            None if kind == "zip" => { let (Place::File(p) | Place::Packed { archive: p, .. }) = &place; guess(&format!("{}/{stem}", p.display())) }
            None => return,
        };
        // The program of a console is not a game.
        if name.starts_with("[BIOS]") { return; }
        self.games.push(Entry { name, kind, place, patch: None });
    }
}

impl Place {
    pub fn read(&self) -> Result<Vec<u8>, String> {
        let bad = |e: std::io::Error| trf!("LECTURE IMPOSSIBLE\n{e}", "CANNOT READ\n{e}");
        let data = match self {
            Place::File(p) => { let f = File::open(p).map_err(bad)?; let mut d = vec![]; f.take(MOST).read_to_end(&mut d).map_err(bad)?; d }
            Place::Packed { archive, at, packed, size, method } => unpack(&mut File::open(archive).map_err(bad)?, (*at, *packed, *size, *method)).ok_or(tr("ARCHIVE ILLISIBLE", "ARCHIVE CANNOT BE READ"))?,
        };
        if !data.starts_with(b"PK\x03\x04") { return Ok(data); }
        // An archive inside the archive: its game, or its largest file.
        let mut inside = Cursor::new(data);
        let list = list(&mut inside).ok_or(tr("ARCHIVE ILLISIBLE", "ARCHIVE CANNOT BE READ"))?;
        let e = list.iter().max_by_key(|e| (GAMES.contains(&split(&e.0).1.as_str()), e.3)).ok_or(tr("ARCHIVE VIDE", "EMPTY ARCHIVE"))?;
        unpack(&mut inside, (e.1, e.2, e.3, e.4)).ok_or(tr("ARCHIVE ILLISIBLE", "ARCHIVE CANNOT BE READ").into())
    }
}

/// Files of an archive already in memory, by name.
pub fn files(data: Vec<u8>, want: impl Fn(&str) -> bool) -> Option<Vec<(String, Vec<u8>)>> {
    let mut f = Cursor::new(data);
    let mut room = MOST;
    // What does not fit in the room left is passed over.
    Some(list(&mut f)?.into_iter().filter(|e| want(&e.0)).filter_map(|e| { room = room.checked_sub(e.3)?; Some((e.0, unpack(&mut f, (e.1, e.2, e.3, e.4))?)) }).collect())
}

type Item = (String, u64, u64, u64, u16);
/// The table at the end of an archive: name, place, packed size, size, method.
fn list(f: &mut (impl Read + Seek)) -> Option<Vec<Item>> {
    let end = f.seek(SeekFrom::End(0)).ok()?;
    let mut tail = vec![0; end.min(66_000) as usize];
    f.seek(SeekFrom::Start(end - tail.len() as u64)).ok()?;
    f.read_exact(&mut tail).ok()?;
    let e = (0..tail.len().checked_sub(21)?).rev().find(|&i| tail[i..].starts_with(b"PK\x05\x06"))?;
    let (mut size, mut at) = (num(&tail, e + 12, 4)?, num(&tail, e + 16, 4)?);
    // More than 4 GB: a second table end says where.
    if at == 0xFFFF_FFFF || num(&tail, e + 10, 2)? == 0xFFFF {
        if let Some(p) = e.checked_sub(20).filter(|&p| tail[p..].starts_with(b"PK\x06\x07")) {
            let mut big = [0; 56];
            f.seek(SeekFrom::Start(num(&tail, p + 8, 8)?)).ok()?;
            f.read_exact(&mut big).ok()?;
            (size, at) = (num(&big, 40, 8)?, num(&big, 48, 8)?);
        }
    }
    if size > MOST || at > end { return None; }
    let mut t = vec![0; size as usize];
    f.seek(SeekFrom::Start(at)).ok()?;
    f.read_exact(&mut t).ok()?;
    let (mut p, mut out) = (0, vec![]);
    while t.get(p..)?.starts_with(b"PK\x01\x02") {
        let (n, extra, note) = (num(&t, p + 28, 2)? as usize, num(&t, p + 30, 2)? as usize, num(&t, p + 32, 2)? as usize);
        let mut v = [num(&t, p + 24, 4)?, num(&t, p + 20, 4)?, num(&t, p + 42, 4)?];
        let (mut x, last) = (p + 46 + n, p + 46 + n + extra);
        while x + 4 <= last {
            let (id, len) = (num(&t, x, 2)?, num(&t, x + 2, 2)? as usize);
            if id == 1 { let mut k = x + 4; for v in &mut v { if *v == 0xFFFF_FFFF { *v = num(&t, k, 8)?; k += 8; } } }
            x += 4 + len;
        }
        let name = String::from_utf8_lossy(t.get(p + 46..p + 46 + n)?).into_owned();
        // Encrypted files, and folders, are of no use.
        if num(&t, p + 8, 2)? & 1 == 0 && !name.ends_with('/') { out.push((name, v[2], v[1], v[0], num(&t, p + 10, 2)? as u16)); }
        p = last + note;
    }
    Some(out)
}
fn num(b: &[u8], at: usize, n: usize) -> Option<u64> { Some(b.get(at..at + n)?.iter().rev().fold(0, |v, &b| v << 8 | b as u64)) }

fn unpack(f: &mut (impl Read + Seek), (at, packed, size, method): (u64, u64, u64, u16)) -> Option<Vec<u8>> {
    if packed > MOST || size > MOST { return None; }
    let mut head = [0; 30];
    f.seek(SeekFrom::Start(at)).ok()?;
    f.read_exact(&mut head).ok()?;
    if !head.starts_with(b"PK\x03\x04") { return None; }
    f.seek(SeekFrom::Current((num(&head, 26, 2)? + num(&head, 28, 2)?) as i64)).ok()?;
    let mut d = vec![0; packed as usize];
    f.read_exact(&mut d).ok()?;
    match method { 0 => Some(d), 8 => inflate(&d, size as usize), _ => None }
}

struct Bits<'a> { d: &'a [u8], at: usize, have: u64, n: u32 }
impl Bits<'_> {
    /// At least 48 bits ready, zeros after the end.
    fn fill(&mut self) { while self.n <= 56 { self.have |= (self.d.get(self.at).copied().unwrap_or(0) as u64) << self.n; self.at += 1; self.n += 8; } }
    fn take(&mut self, n: u32) -> usize { let v = self.have & (1 << n) - 1; self.have >>= n; self.n -= n; v as usize }
    fn over(&self) -> bool { self.at > self.d.len() + 8 }
}
/// Codes of up to `FAST` bits are found at once; the others by their length, in order.
struct Codes { fast: Vec<u16>, count: [u16; 16], symbols: Vec<u16> }
const FAST: u32 = 10;
impl Codes {
    fn new(lengths: &[u8]) -> Codes {
        let mut count = [0; 16];
        for &l in lengths { count[l as usize] += 1; }
        count[0] = 0;
        let mut symbols: Vec<u16> = (0..lengths.len() as u16).filter(|&s| lengths[s as usize] != 0).collect();
        symbols.sort_by_key(|&s| lengths[s as usize]);
        // Length in the low 4 bits, symbol above; 0 where the code is longer.
        let mut fast = vec![0; 1 << FAST];
        let (mut code, mut k) = (0u32, 0);
        for l in 1..=FAST {
            for _ in 0..count[l as usize] {
                let mut i = (code.reverse_bits() >> (32 - l)) as usize;
                while i < fast.len() { fast[i] = symbols[k] << 4 | l as u16; i += 1 << l; }
                code += 1; k += 1;
            }
            code <<= 1;
        }
        Codes { fast, count, symbols }
    }
    fn next(&self, b: &mut Bits) -> Option<usize> {
        let f = self.fast[b.have as usize & (1 << FAST) - 1];
        if f != 0 { b.take(f as u32 & 15); return Some(f as usize >> 4); }
        let (mut code, mut first, mut index) = (0, 0, 0);
        for &n in &self.count[1..] {
            code |= b.take(1);
            let n = n as usize;
            if code < first + n { return self.symbols.get(index + code - first).map(|&s| s as usize); }
            index += n;
            first = (first + n) << 1;
            code <<= 1;
        }
        None
    }
}
pub fn inflate(d: &[u8], size: usize) -> Option<Vec<u8>> {
    let (mut b, mut out) = (Bits { d, at: 0, have: 0, n: 0 }, Vec::with_capacity(size));
    loop {
        b.fill();
        let last = b.take(1) == 1;
        let (codes, far) = match b.take(2) {
            0 => {
                let at = b.at - (b.n / 8) as usize;
                let n = num(d, at, 2)? as usize;
                out.extend(d.get(at + 4..at + 4 + n)?);
                (b.at, b.have, b.n) = (at + 4 + n, 0, 0);
                if out.len() > size { return None; }
                if last { break; }
                continue;
            }
            1 => { let l: Vec<u8> = (0..288).map(|i| match i { 0..=143 => 8, 144..=255 => 9, 256..=279 => 7, _ => 8 }).collect(); (Codes::new(&l), Codes::new(&[5; 30])) }
            2 => {
                let (n, m, k) = (b.take(5) + 257, b.take(5) + 1, b.take(4) + 4);
                let mut l = [0; 19];
                for &i in &[16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15][..k] { b.fill(); l[i] = b.take(3) as u8; }
                let (codes, mut l) = (Codes::new(&l), vec![]);
                while l.len() < n + m {
                    b.fill();
                    let (v, times) = match codes.next(&mut b)? { 16 => (*l.last()?, b.take(2) + 3), 17 => (0, b.take(3) + 3), 18 => (0, b.take(7) + 11), s => (s as u8, 1) };
                    l.extend(std::iter::repeat_n(v, times));
                }
                (Codes::new(&l[..n]), Codes::new(&l[n..n + m]))
            }
            _ => return None,
        };
        loop {
            b.fill();
            let s = codes.next(&mut b)?;
            if s < 256 { out.push(s as u8); if out.len() > size { return None; } continue; }
            if s == 256 { break; }
            let s = s - 257;
            let n = match s { 0..=7 => s + 3, 28 => 258, 8..=27 => { let e = (s - 4) / 4; ((4 + s % 4) << e) + 3 + b.take(e as u32) } _ => return None };
            let f = far.next(&mut b)?;
            b.fill();
            let back = if f < 4 { f + 1 } else if f < 30 { let e = (f - 2) / 2; ((2 + f % 2) << e) + 1 + b.take(e as u32) } else { return None };
            let from = out.len().checked_sub(back)?;
            if out.len() + n > size || b.over() { return None; }
            if back >= n { out.extend_from_within(from..from + n); } else { for i in 0..n { out.push(out[from + i]); } }
        }
        if last { break; }
    }
    (out.len() == size && !b.over()).then_some(out)
}

#[test]
fn archives_in_archives() {
    // "abcabcabcabcabcabc!" packed with fixed codes.
    let packed = [0x4B, 0x4C, 0x4A, 0x4E, 0x44, 0x45, 0x8A, 0x00];
    assert_eq!(inflate(&packed, 19).as_deref(), Some(&b"abcabcabcabcabcabc!"[..]));
    // Cut short, or larger than promised: refused.
    assert!(inflate(&packed[..4], 19).is_none() && inflate(&packed, 18).is_none() && inflate(&[], 5).is_none());
    let zip = |name: &str, d: &[u8]| {
        let (n, l) = ((name.len() as u16).to_le_bytes(), (d.len() as u32).to_le_bytes());
        let mut o = [b"PK\x03\x04", &[0; 14][..], &l, &l, &n, &[0; 2], name.as_bytes(), d].concat();
        let at = (o.len() as u32).to_le_bytes();
        let t = [b"PK\x01\x02", &[0; 16][..], &l, &l, &n, &[0; 16], name.as_bytes()].concat();
        o.extend([&t[..], b"PK\x05\x06", &[0; 6], &[1, 0], &(t.len() as u32).to_le_bytes(), &at, &[0; 2]].concat());
        o
    };
    let inside = files(zip("a/b.ips", b"PATCHEOF"), |n| n.ends_with(".ips"));
    assert_eq!(inside, Some(vec![("a/b.ips".into(), b"PATCHEOF".to_vec())]));
    let dir = std::env::temp_dir().join(format!("gb-recomp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("tout gba.zip"), zip("Jeux/Zelda (France).zip", &zip("autre.gba", b"rom"))).unwrap();
    std::fs::write(dir.join("Zelda (France).gb"), b"autre").unwrap();
    let l = Library::scan(&dir);
    let game = l.games[1].place.read();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(l.games.iter().map(|g| g.id()).collect::<Vec<_>>(), ["Zelda (France).gb", "Zelda (France).gba"]);
    assert_eq!(game, Ok(b"rom".to_vec()));
}
