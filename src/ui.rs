//! Launcher, pause menu, saved states, achievements and settings.
//! Nothing here depends on Windows, so that every screen can be drawn and tested anywhere.
use crate::lang::{self, tr, trf};
use crate::{cheats::{self, Cheat}, disk::{self, limit, weight, Room, LIMITS}, filter::{blend, names, share, Source}, mods::{self, Ask, Page as Mods, Pick}, ra::Book, zip::{Entry, KINDS}};
use std::{collections::HashMap, path::{Path, PathBuf}};

pub const W: usize = 640;
pub const H: usize = 360;
/// Places are given on 640 x 360 points, each drawn with 2 x 2 dots: covers need the detail.
pub const DOTS: usize = 2;
pub const PW: usize = W * DOTS;
pub const PH: usize = H * DOTS;
pub type Screen = [u32; PW * PH];
const D: i32 = DOTS as i32;

const BLACK: u32 = 0x08090D;
const WHITE: u32 = 0xFFFFFF;
const PANEL: u32 = 0x1D202B;
const EDGE: u32 = 0x3A4056;
const PALE: u32 = 0xC8CCDC;
const GREY: u32 = 0x868CA0;
const GOLD: u32 = 0xF2C14E;
const RED: u32 = 0xB83232;
/// A colour for each console.
const CONSOLE: [u32; 3] = [0x9BBC0F, 0xE0488C, 0x7C78E8];
/// One for each place of a saved state.
pub const SLOTS: usize = 6;
const CARD: [u32; SLOTS] = [0xE0488C, 0xF2C14E, 0x9BBC0F, 0x35B8C8, 0x7C78E8, 0xF07A3C];

const ARROW: u8 = 96;
const STAR: u8 = 97;
#[rustfmt::skip]
static FONT: [u64; 67] = [
    0,0x183C3C1818001800,0x6C6C480000000000,0x6CFE6C6CFE6C0000,0x107CD07C16FC1000,0xC6CC183066C60000,0x386C3876DCCC7600,0x1818300000000000,
    0x0C18303030180C00,0x30180C0C0C183000,0x00663CFF3C660000,0x0018187E18180000,0x0000000000181830,0x0000007E00000000,0x0000000000181800,0x060C183060C08000,
    0x384CC6C6C6643800,0x1838181818187E00,0x7CC60E3C78E0FE00,0x7E0C183C06C67C00,0x1C3C6CCCFE0C0C00,0xFCC0FC0606C67C00,0x3C60C0FCC6C67C00,0xFEC60C1830303000,
    0x7CC6C67CC6C67C00,0x7CC6C67E060C7800,0x0018180018180000,0x0018180018183000,0x0C18306030180C00,0x00007E007E000000,0x6030180C18306000,0x7CC60C1818001800,
    0x7CC6DEDEDEC07C00,0x386CC6C6FEC6C600,0xFCC6C6FCC6C6FC00,0x3C66C0C0C0663C00,0xF8CCC6C6C6CCF800,0xFEC0C0FCC0C0FE00,0xFEC0C0FCC0C0C000,0x3E60C0CEC6663E00,
    0xC6C6C6FEC6C6C600,0x7E18181818187E00,0x1E060606C6C67C00,0xC6CCD8F0F8DCCE00,0x6060606060607E00,0xC6EEFEFED6C6C600,0xC6E6F6FEDECEC600,0x7CC6C6C6C6C67C00,
    0xFCC6C6C6FCC0C000,0x7CC6C6C6DECC7A00,0xFCC6C6CEF8DCCE00,0x78CCC07C06C67C00,0x7E18181818181800,0xC6C6C6C6C6C67C00,0xC6C6C6EE7C381000,0xC6C6D6FEFEEEC600,
    0xC6EE7C387CEEC600,0x6666663C18181800,0xFE0E1C3870E0FE00,0x3C30303030303C00,0xC06030180C060200,0x3C0C0C0C0C0C3C00,0x10386CC600000000,0x00000000000000FE,
    0x4060707870604000,0x1038FE7C386C4400,0x02060CD870200000,
];

/// In a picture `wide` dots wide.
fn fill(s: &mut [u32], wide: usize, x: i32, y: i32, w: i32, h: i32, c: u32) {
    let (from, to) = (x.clamp(0, wide as i32) as usize, (x + w).clamp(0, wide as i32) as usize);
    if from < to { for row in s.chunks_exact_mut(wide).take((y + h).max(0) as usize).skip(y.max(0) as usize) { row[from..to].fill(c); } }
}
fn rect(s: &mut Screen, x: i32, y: i32, w: i32, h: i32, c: u32) { fill(s, PW, x * D, y * D, w * D, h * D, c); }
fn letter(s: &mut [u32], wide: usize, x: i32, y: i32, g: u8, c: u32, size: i32) {
    let bits = FONT[(g as usize).wrapping_sub(32).min(66)];
    for k in 0..64 { if bits >> (63 - k) & 1 != 0 { fill(s, wide, x + k % 8 * size, y + k / 8 * size, size, size, c); } }
}
fn glyph(s: &mut Screen, x: i32, y: i32, g: u8, c: u32, size: i32) { letter(s, PW, x * D, y * D, g, c, size * D); }
/// A picture `from`, `fw` dots wide, at any size and place: the same dots when the size is the same.
fn paste(s: &mut [u32], wide: usize, [x, y, w, h]: [i32; 4], from: &[u32], fw: usize) {
    if w <= 0 || h <= 0 || fw == 0 || from.len() < fw { return; }
    let fh = from.len() / fw;
    // Two points for each dot, both ways: smooth enough when it shrinks.
    let two = |k: i32, n: i32, of: usize| [1, 3].map(|q| (k as usize * 4 + q) * of / (n as usize * 4));
    let columns: Vec<[usize; 2]> = (x.max(0)..(x + w).min(wide as i32)).map(|i| two(i - x, w, fw)).collect();
    let half = |a: u32, b: u32| (a & b) + ((a ^ b) >> 1 & 0x7F7F7F);
    let (top, end) = (y.max(0) as usize, (y + h).clamp(0, (s.len() / wide) as i32) as usize);
    if top >= end || columns.is_empty() { return; }
    share(&mut s[top * wide..end * wide], wide, |first, part| for (j, row) in part.chunks_exact_mut(wide).enumerate() {
        let [a, b] = two((top + first + j) as i32 - y, h, fh).map(|r| &from[r * fw..][..fw]);
        let row = &mut row[x.max(0) as usize..];
        if x == 0 && w as usize == fw && std::ptr::eq(a, b) { row[..fw].copy_from_slice(a); continue; }
        for (o, &[l, r]) in row.iter_mut().zip(&columns) { *o = half(half(a[l], a[r]), half(b[l], b[r])); }
    });
}
crate::gpu::wide! { fn tint(dots: &mut [u32], c: u32, n: u32) { for d in dots.iter_mut() { *d = blend(*d, c, n); } } }
/// `n` 256ths of black over a part of the screen, in dots.
fn shade(s: &mut Screen, [x, y, w, h]: [i32; 4], n: u32) {
    if n == 0 { return; }
    let (from, to) = (x.clamp(0, PW as i32) as usize, (x + w).clamp(0, PW as i32) as usize);
    for row in s.chunks_exact_mut(PW).take((y + h).max(0) as usize).skip(y.max(0) as usize) { tint(&mut row[from..to.max(from)], BLACK, n); }
}
/// Upper case without accents, like most cartridges.
fn fold(c: char) -> u8 {
    match c {
        'à' | 'â' | 'ä' | 'À' | 'Â' => b'A', 'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' => b'E', 'î' | 'ï' => b'I',
        'ô' | 'ö' | 'ō' => b'O', 'ù' | 'û' | 'ü' | 'ū' => b'U', 'ç' | 'Ç' => b'C', '’' | '`' => b'\'', '~' | '–' => b'-',
        ' '..='z' => c.to_ascii_uppercase() as u8, _ => b'?',
    }
}
fn text(s: &mut Screen, x: i32, y: i32, t: &str, c: u32) { for (i, ch) in t.chars().enumerate() { glyph(s, x + i as i32 * 8, y, fold(ch), c, 1); } }
/// At most `n` characters; a selected line that is too long slides.
fn fitted(t: &str, n: usize, slide: Option<u32>) -> String {
    let len = t.chars().count();
    if len <= n { return t.into(); }
    let Some(tick) = slide else { return t.chars().take(n - 1).chain(['.']).collect() };
    let turn = len - n + 8;
    t.chars().skip((tick as usize / 10 % turn).saturating_sub(4).min(len - n)).take(n).collect()
}

/// Rounded corners.
fn round(s: &mut Screen, x: i32, y: i32, w: i32, h: i32, r: i32, c: u32) { curved(s, [x, y, w, h].map(|v| v * D), r * D, c); }
/// The same, placed on the dots.
fn curved(s: &mut Screen, [x, y, w, h]: [i32; 4], r: i32, c: u32) {
    for j in 0..h {
        // How far the line starts from the side, in the corners.
        let d = (r - 1 - j).max(j - (h - r)).max(0);
        let cut = if d == 0 { 0 } else { r - ((r * r - d * d).max(0) as f32).sqrt().round() as i32 };
        fill(s, PW, x + cut, y + j, w - 2 * cut, 1, c);
    }
}
fn panel(s: &mut Screen, x: i32, y: i32, w: i32, h: i32, edge: u32) { round(s, x, y, w, h, 6, edge); round(s, x + 1, y + 1, w - 2, h - 2, 5, PANEL); }
fn middle(s: &mut Screen, x: i32, y: i32, t: &str, c: u32) { text(s, x - t.chars().count() as i32 * 4, y, t, c); }

#[derive(Default, Clone)]
pub struct Input {
    pub up: bool, pub down: bool, pub left: bool, pub right: bool, pub ok: bool, pub back: bool, pub menu: bool,
    pub page_up: bool, pub page_down: bool, pub erase: bool,
    pub text: String,
    /// Last key pressed, as a Windows virtual key.
    pub key: Option<u16>,
}

/// Buttons in the order of the consoles, from the lowest bit up.
pub fn buttons() -> [&'static str; 10] { ["A", "B", "SELECT", "START", tr("DROITE", "RIGHT"), tr("GAUCHE", "LEFT"), tr("HAUT", "UP"), tr("BAS", "DOWN"), "R", "L"] }
pub type Keys = [u16; 10];
/// Places on the keyboard, whatever is printed on the keys.
pub const PLACES: Keys = [0x2D, 0x2C, 0x2A, 0x1C, 0x14D, 0x14B, 0x148, 0x150, 0x11, 0x10];

fn key_name(k: u16) -> String {
    match k {
        0x30..=0x39 | 0x41..=0x5A => (k as u8 as char).to_string(),
        0x60..=0x69 => trf!("PAVE {}", "NUMPAD {}", k - 0x60), 0x70..=0x7B => format!("F{}", k - 0x6F),
        0 => tr("D'ORIGINE", "DEFAULT").into(), 0x0D => tr("ENTREE", "ENTER").into(), 0x10 => tr("MAJ", "SHIFT").into(), 0x11 => "CTRL".into(), 0x12 => "ALT".into(), 0x20 => tr("ESPACE", "SPACE").into(), 0x09 => "TAB".into(), 0x08 => tr("RETOUR", "BACKSPACE").into(),
        0x25 => tr("GAUCHE", "LEFT").into(), 0x26 => tr("HAUT", "UP").into(), 0x27 => tr("DROITE", "RIGHT").into(), 0x28 => tr("BAS", "DOWN").into(),
        _ => trf!("TOUCHE {k}", "KEY {k}"),
    }
}

/// Choices of the settings: what they say, and what they do.
pub const HD: [u8; 3] = [1, 2, 4];
pub fn ahead() -> [&'static str; 4] { [tr("D'ORIGINE", "DEFAULT"), tr("1 IMAGE PLUS TOT", "1 FRAME EARLIER"), tr("2 IMAGES PLUS TOT", "2 FRAMES EARLIER"), tr("3 IMAGES PLUS TOT", "3 FRAMES EARLIER")] }
pub const FAST: [u32; 3] = [2, 4, 8];
/// Shades of the first Game Boy: layers, then both kinds of sprites.
/// French, English.
pub const SHADES: [((&str, &str), [[u32; 4]; 3]); 6] = [
    (("GRIS", "GREY"), [[0xFFFFFF, 0xAAAAAA, 0x555555, 0]; 3]),
    (("VERT 1989", "GREEN 1989"), [[0xE0F8CF, 0x86C06C, 0x306850, 0x071821]; 3]),
    (("POCKET", "POCKET"), [[0xC4CFA1, 0x8B956D, 0x4D533C, 0x1F1F1F]; 3]),
    (("ROUGE", "RED"), [[0xFFFFFF, 0xFF8484, 0x943A3A, 0], [0xFFFFFF, 0x7BFF31, 0x008400, 0], [0xFFFFFF, 0x63A5FF, 0x0000FF, 0]]),
    (("BLEU", "BLUE"), [[0xFFFFFF, 0x63A5FF, 0x0000FF, 0], [0xFFFFFF, 0xFF8484, 0x943A3A, 0], [0xFFFFFF, 0x7BFF31, 0x008400, 0]]),
    (("CREPUSCULE", "DUSK"), [[0xFFF6D3, 0xF9A875, 0xEB6B6F, 0x7C3F58]; 3]),
];

/// An achievement won that the server does not know yet: player, number, hash of the game, and when.
#[derive(Clone, PartialEq)]
pub struct Waiting { pub user: String, pub id: u32, pub hash: String, pub when: u64 }

#[derive(Clone, PartialEq)]
pub struct Config {
    pub dir: PathBuf, pub full: bool,
    /// Texts in English, or in French.
    pub english: bool,
    /// Pictures shown at the beat of the screen.
    pub sync: bool,
    /// Numbers in `filter::names`, `HD`, `SHADES`, `ahead`, `FAST`.
    pub filter: u8, pub hd: u8, pub shades: u8, pub ahead: u8, pub fast: u8,
    /// Colours of the screen of the console; sound of the GBA smoothed.
    pub tint: bool, pub soft: bool,
    /// Covers of the games, from the Internet.
    pub covers: bool,
    /// Number in `disk::LIMITS`: what the pictures may take.
    pub room: u8,
    /// 0 to 10.
    pub volume: u8,
    /// 0 for the usual one.
    pub keys: Keys,
    pub favorites: Vec<String>, pub recents: Vec<String>,
    /// RetroAchievements: the token stands for the password, which is never kept.
    pub user: String, pub token: String, pub waiting: Vec<Waiting>,
    /// Not written: name and password to try, and what the server said.
    pub ask: Option<(String, String)>, pub said: String,
}
impl Default for Config {
    fn default() -> Config {
        Config { dir: PathBuf::new(), full: false, english: lang::usual(), sync: true, filter: 0, hd: 2, shades: 0, ahead: 0, fast: 1, tint: false, soft: true, covers: true, room: 1, volume: 10, keys: [0; 10], favorites: vec![], recents: vec![],
            user: String::new(), token: String::new(), waiting: vec![], ask: None, said: String::new() }
    }
}
impl Config {
    pub fn read(t: &str) -> Config {
        let mut c = Config::default();
        for (k, v) in t.lines().filter_map(|l| l.split_once('=')) {
            let below = |n: usize, or: u8| v.parse().ok().filter(|&f: &u8| (f as usize) < n).unwrap_or(or);
            match k {
                "dossier" => c.dir = v.into(),
                "plein_ecran" => c.full = v == "1",
                "langue" => c.english = v == "en",
                "synchro" => c.sync = v == "1",
                "filtre" => c.filter = below(names().len(), 0),
                "rotations" => c.hd = below(HD.len(), 2),
                "palette" => c.shades = below(SHADES.len(), 0),
                "avance" => c.ahead = below(ahead().len(), 0),
                "rapide" => c.fast = below(FAST.len(), 1),
                "couleurs" => c.tint = v == "1",
                "adouci" => c.soft = v == "1",
                "jaquettes" => c.covers = v == "1",
                "place" => c.room = below(LIMITS.len(), 1),
                "volume" => c.volume = below(11, 10),
                "touches" => { let list: Vec<u16> = v.split(' ').filter_map(|k| k.parse().ok()).collect(); if let Ok(list) = list.try_into() { c.keys = list; } }
                "favori" => c.favorites.push(v.into()),
                "recent" => c.recents.push(v.into()),
                "compte" => c.user = v.into(),
                "jeton" => c.token = v.into(),
                "attente" => if let [user, id, hash, when] = v.split(' ').collect::<Vec<_>>()[..] {
                    if let (Ok(id), Ok(when)) = (id.parse(), when.parse()) { c.waiting.push(Waiting { user: user.into(), id, hash: hash.into(), when }); }
                },
                _ => {}
            }
        }
        c
    }
    /// Most that the pictures may take, in bytes.
    pub fn most(&self) -> u64 { LIMITS[self.room as usize] * 1_000_000 }
    pub fn write(&self) -> String {
        let mut t = format!("dossier={}\nplein_ecran={}\nlangue={}\nsynchro={}\nfiltre={}\nrotations={}\npalette={}\navance={}\nrapide={}\ncouleurs={}\nadouci={}\njaquettes={}\nplace={}\nvolume={}\ntouches={}\ncompte={}\njeton={}\n", self.dir.display(), self.full as u8, if self.english { "en" } else { "fr" }, self.sync as u8, self.filter, self.hd, self.shades, self.ahead, self.fast, self.tint as u8, self.soft as u8, self.covers as u8, self.room, self.volume, self.keys.map(|k| k.to_string()).join(" "), self.user, self.token);
        for f in &self.favorites { t += &format!("favori={f}\n"); }
        for r in &self.recents { t += &format!("recent={r}\n"); }
        for w in &self.waiting { t += &format!("attente={} {} {} {}\n", w.user, w.id, w.hash, w.when); }
        t
    }
}

fn step(at: usize, n: usize, i: &Input) -> usize {
    if n == 0 { return 0; }
    if i.down { (at + 1) % n } else if i.up { (at + n - 1) % n } else { at }
}
/// `at`, one step further or back among `n`.
fn turn(at: u8, n: usize, back: bool) -> u8 { ((at as usize + if back { n - 1 } else { 1 }) % n) as u8 }

/// Settings shared by the launcher and the pause menu.
#[derive(Clone, Copy, PartialEq)]
enum Page { Settings, Keys, Account, Help }
/// `lines`: one more in the launcher, for the disk.
struct Settings { page: Page, at: usize, lines: usize, waiting: bool, user: String, pass: String }
const SETTINGS: usize = 16;
/// The other keys, on the keyboard and on the pad.
fn help() -> [(&'static str, &'static str); 9] { [("MENU", tr("ECHAP", "ESC")), (tr("PLEIN ECRAN", "FULL SCREEN"), "F11"), (tr("SAUVER L'ETAT", "SAVE STATE"), "F5"), (tr("CHARGER L'ETAT", "LOAD STATE"), "F7"), (tr("AVANCE RAPIDE", "FAST FORWARD"), tr("TENIR TAB", "HOLD TAB")),
    (tr("REVENIR EN ARRIERE", "REWIND"), tr("TENIR RETOUR", "HOLD BACKSPACE")), (tr("MANETTE: MENU", "PAD: MENU"), "SELECT+START"), (tr("MANETTE: RAPIDE", "PAD: FAST FORWARD"), tr("GACHETTE DROITE", "RIGHT TRIGGER")), (tr("MANETTE: REVENIR", "PAD: REWIND"), tr("GACHETTE GAUCHE", "LEFT TRIGGER"))] }

impl Settings {
    fn new() -> Settings { Settings { page: Page::Settings, at: 0, lines: SETTINGS, waiting: false, user: String::new(), pass: String::new() } }
    /// True once left.
    fn update(&mut self, i: &Input, c: &mut Config) -> bool {
        match self.page {
            Page::Keys => {
                if self.waiting {
                    match i.key { Some(0x1B) => self.waiting = false, Some(k) => { c.keys[self.at] = k; self.waiting = false; } None => {} }
                    return false;
                }
                if i.back { self.page = Page::Settings; self.at = 12; return false; }
                if i.ok { if self.at == 10 { c.keys = [0; 10]; } else { self.waiting = true; } }
                self.at = step(self.at, 11, i);
            }
            Page::Account => {
                if i.back { *self = Settings { at: 13, lines: self.lines, ..Settings::new() }; return false; }
                if !c.token.is_empty() { if i.ok { c.token.clear(); c.said.clear(); } return false; }
                let field = match self.at { 0 => Some(&mut self.user), 1 => Some(&mut self.pass), _ => None };
                if let Some(f) = field { if i.erase { f.pop(); } if f.chars().count() < 64 { *f += &i.text; } }
                if i.ok {
                    if self.at < 2 { self.at += 1; }
                    else if !self.user.is_empty() && !self.pass.is_empty() { c.ask = Some((self.user.trim().into(), std::mem::take(&mut self.pass))); c.said = tr("CONNEXION...", "CONNECTING...").into(); }
                    else { c.said = tr("NOM ET MOT DE PASSE, SVP", "NAME AND PASSWORD, PLEASE").into(); }
                    return false;
                }
                self.at = step(self.at, 3, &Input { down: i.down || i.menu, ..i.clone() });
            }
            Page::Help => if i.back || i.ok { self.page = Page::Settings; },
            Page::Settings => {
                if i.back { return true; }
                let less = i.left;
                if i.right || i.ok || less {
                    match self.at {
                        0 => c.full = !c.full,
                        1 => c.volume = if less { c.volume.saturating_sub(1) } else if i.ok && c.volume == 10 { 0 } else { (c.volume + 1).min(10) },
                        2 => c.filter = turn(c.filter, names().len(), less),
                        3 => c.hd = turn(c.hd, HD.len(), less),
                        4 => c.tint = !c.tint,
                        5 => c.shades = turn(c.shades, SHADES.len(), less),
                        6 => c.soft = !c.soft,
                        7 => c.ahead = turn(c.ahead, ahead().len(), less),
                        8 => c.sync = !c.sync,
                        9 => c.fast = turn(c.fast, FAST.len(), less),
                        10 => c.covers = !c.covers,
                        11 => { let d = Config::default(); (c.volume, c.filter, c.hd, c.tint, c.shades, c.soft, c.ahead, c.sync, c.fast) = (d.volume, d.filter, d.hd, d.tint, d.shades, d.soft, d.ahead, d.sync, d.fast); }
                        15 => { c.english = !c.english; lang::set(c.english); }
                        _ if !i.ok => {}
                        12 => { self.page = Page::Keys; self.at = 0; return false; }
                        13 => { *self = Settings { page: Page::Account, user: c.user.clone(), lines: self.lines, ..Settings::new() }; return false; }
                        14 => { self.page = Page::Help; return false; }
                        _ => {}
                    }
                }
                self.at = step(self.at, self.lines, i);
            }
        }
        false
    }
    fn draw(&self, s: &mut Screen, c: &Config, tick: u32) {
        let line = |a: &str, b: &str| (a.to_string(), b.to_string());
        match self.page {
            Page::Settings => {
                let (x, y) = menu(s, tr("REGLAGES", "SETTINGS"), &[line(tr("PLEIN ECRAN", "FULL SCREEN"), ""), line("VOLUME", ""),
                line(tr("FILTRE", "FILTER"), names()[c.filter as usize]), line(tr("ROTATIONS HD (GBA)", "HD ROTATIONS (GBA)"), &match HD[c.hd as usize] { 1 => tr("NON", "NO").to_string(), n => format!("X{n}") }), line(tr("COULEURS DE LA CONSOLE", "COLOURS OF THE CONSOLE"), ""),
                line("PALETTE (GB)", ""), line(tr("SON ADOUCI (GBA)", "SMOOTH SOUND (GBA)"), ""), line(tr("REPONSE", "RESPONSE"), ahead()[c.ahead as usize]),
                line(tr("SYNCHRO DE L'ECRAN", "SCREEN SYNC"), ""), line(tr("AVANCE RAPIDE", "FAST FORWARD"), &format!("X{}", FAST[c.fast as usize])), line(tr("JAQUETTES (INTERNET)", "COVERS (INTERNET)"), ""), line(tr("REGLAGES D'ORIGINE", "DEFAULT SETTINGS"), ""), line(tr("TOUCHES", "KEYS"), "..."), line("RETROACHIEVEMENTS", if c.token.is_empty() { tr("NON CONNECTE", "NOT CONNECTED") } else { &c.user }), line(tr("AUTRES COMMANDES", "OTHER CONTROLS"), "..."), line(tr("LANGUE", "LANGUAGE"), tr("FRANCAIS", "ENGLISH")), line(tr("ESPACE DISQUE", "DISK SPACE"), "...")][..self.lines], self.at, tick);
                for (k, on) in [(0, c.full), (4, c.tint), (6, c.soft), (8, c.sync), (10, c.covers)] {
                    let y = y + k * 16 - 1;
                    round(s, x - 22, y, 22, 10, 5, if on { 0x4FB860 } else { GREY });
                    round(s, if on { x - 11 } else { x - 21 }, y + 1, 10, 8, 4, WHITE);
                }
                for k in 0..10 { let h = 1 + k * 7 / 9; rect(s, x - 58 + k * 6, y + 23 - h, 4, h + 1, if k < c.volume as i32 { GOLD } else { GREY }); }
                let ((french, english), shades) = SHADES[c.shades as usize];
                let name = tr(french, english);
                text(s, x - 48 - name.len() as i32 * 8, y + 80, name, WHITE);
                for (k, &c) in shades[0].iter().enumerate() { rect(s, x - 41 + k as i32 * 10, y + 79, 11, 10, WHITE); rect(s, x - 40 + k as i32 * 10, y + 80, 9, 8, c); }
            }
            Page::Keys => {
                let mut l: Vec<_> = (0..10).map(|b| (buttons()[b].to_string(), if self.waiting && b == self.at { tr("APPUYEZ...", "PRESS...").into() } else { key_name(c.keys[b]) })).collect();
                l.push(line(tr("REMETTRE A ZERO", "RESET"), ""));
                menu(s, tr("TOUCHES", "KEYS"), &l, self.at, tick);
            }
            Page::Help => { menu(s, tr("AUTRES COMMANDES", "OTHER CONTROLS"), &help().map(|l| line(l.0, l.1)), usize::MAX, tick); }
            Page::Account => {
                let blink = |k: usize| if self.at == k && tick / 20 % 2 == 0 { "_" } else { "" };
                let end = |t: String| { let n = t.chars().count(); t.chars().skip(n.saturating_sub(22)).collect::<String>() };
                if c.token.is_empty() {
                    menu(s, "RETROACHIEVEMENTS", &[(tr("NOM", "NAME").into(), end(format!("{}{}", self.user, blink(0)))), (tr("MOT DE PASSE", "PASSWORD").into(), end(format!("{}{}", "*".repeat(self.pass.chars().count()), blink(1)))), line(tr("SE CONNECTER", "LOG IN"), "")], self.at, tick);
                } else { menu(s, "RETROACHIEVEMENTS", &[line(tr("SE DECONNECTER", "LOG OUT"), &c.user)], 0, tick); }
                middle(s, 320, 232, &c.said, GOLD);
                middle(s, 320, 248, tr("LE MOT DE PASSE N'EST PAS CONSERVE", "THE PASSWORD IS NOT KEPT"), PALE);
            }
        }
    }
}

/// Writes a message at the bottom left of a finished picture, `w` dots wide.
pub fn stamp(dots: &mut [u32], w: usize, t: &str) {
    let h = (dots.len() / w) as i32;
    let size = (h / 240).max(1);
    fill(dots, w, 8 * size, h - 20 * size, (t.chars().count() as i32 * 8 + 4) * size, 12 * size, BLACK);
    for (k, c) in t.chars().enumerate() { letter(dots, w, (10 + k as i32 * 8) * size, h - 18 * size, fold(c), WHITE, size); }
}

/// Pictures by name: achievements, covers, mods. Width, then dots; none when they cannot be had.
pub type Pictures = HashMap<String, Option<(usize, Vec<u32>)>>;
/// An achievement just won: slides in at the top, stays, and leaves.
pub struct Toast { pub title: String, pub text: String, pub badge: String, pub at: u32 }
impl Toast {
    const MOVE: u32 = 20;
    const STAY: u32 = 240;
    pub fn new(title: String, text: String, badge: String) -> Toast { Toast { title, text, badge, at: 0 } }
    /// Over a finished picture, `w` dots wide; false once it is over.
    pub fn draw(&mut self, dots: &mut [u32], w: usize, badges: &Pictures) -> bool {
        let (wide, size) = (w as i32, (dots.len() as i32 / w as i32 / 240).max(1));
        // On a narrow window the end of the words goes.
        let n = (((wide / size - 60) / 8).max(4) as usize).min(self.title.chars().count().max(self.text.chars().count()).clamp(16, 38));
        let (tw, th) = ((n as i32 * 8 + 48) * size, 40 * size);
        let shown = slow(self.at + 1, Self::MOVE) - slow(self.at.saturating_sub(Self::MOVE + Self::STAY), Self::MOVE);
        let (x, y) = ((wide - tw) / 2, (shown * (th + 8 * size) as f32) as i32 - th);
        fill(dots, w, x - size, y - size, tw + 2 * size, th + 2 * size, GOLD);
        fill(dots, w, x, y, tw, th, BLACK);
        match badges.get(&self.badge) {
            // It turns twice on itself.
            Some(Some((bw, b))) => { let bs = ((32 * size) as f32 * (slow(self.at.saturating_sub(Self::MOVE / 2), 50) * std::f32::consts::TAU).cos().abs()) as i32; paste(dots, w, [x + 20 * size - bs / 2, y + 4 * size, bs, 32 * size], b, *bw); }
            _ => letter(dots, w, x + 8 * size, y + 8 * size, STAR, GOLD, 3 * size),
        }
        for (t, dy, c) in [(&self.title, 9, GOLD), (&self.text, 23, WHITE)] {
            for (k, ch) in fitted(t, n, Some(self.at)).chars().enumerate() { letter(dots, w, x + (42 + k as i32 * 8) * size, y + dy * size, fold(ch), c, size); }
        }
        // A light crosses it, and stars fly out of the badge.
        let gleam = x + (self.at as i32 - Self::MOVE as i32) * 9 * size;
        let tall = (dots.len() / w) as i32;
        for j in (-y).max(0)..th.min(tall - y) {
            let row = (y + j) as usize * w;
            let at = |v: i32| row + v.clamp(x.max(0), (x + tw).min(wide)) as usize;
            for c in &mut dots[at(gleam - j)..at(gleam - j + 14 * size)] { *c = blend(*c, WHITE, 90); }
        }
        let t = slow(self.at.saturating_sub(Self::MOVE), 45);
        if t > 0.0 && t < 0.98 {
            for k in 0..12 {
                let (sin, cos) = (k as f32 * std::f32::consts::TAU / 12.0).sin_cos();
                let far = t * (if k % 2 == 0 { 70 } else { 46 } * size) as f32;
                letter(dots, w, x + 16 * size + (cos * far) as i32, y + 16 * size + (sin * far) as i32, STAR, if k % 2 == 0 { GOLD } else { WHITE }, size);
            }
        }
        self.at += 1;
        self.at < 2 * Self::MOVE + Self::STAY
    }
}

/// The picture kept with a state, of the size of the screen of the console.
pub struct Slot { pub shot: Vec<u32>, pub wide: usize, /** Seconds since then. */ pub age: u64 }
pub type Slots = [Option<Slot>; SLOTS];
fn ago(age: u64) -> String { match age { 0..60 => tr("A L'INSTANT", "JUST NOW").into(), a @ 60..3600 => trf!("IL Y A {} MIN", "{} MIN AGO", a / 60), a @ 3600..86400 => trf!("IL Y A {} H", "{} H AGO", a / 3600), a => trf!("IL Y A {} J", "{} D AGO", a / 86400) } }

/// Two notes go up when a state is saved, down when it comes back, for `n` samples of `rate` a second.
pub fn chime(up: bool, rate: u32) -> Vec<[i16; 2]> {
    let n = rate / 5;
    (0..n).map(|k| {
        let first = k < n / 3;
        let t = (if first { k } else { k - n / 3 }) as f32 / rate as f32;
        let v = (t * if first == up { 784.0 } else { 1175.0 } * std::f32::consts::TAU).sin() * (-t * 22.0).exp() * 5000.0;
        [v as i16; 2]
    }).collect()
}

/// From 0 to 1, slower and slower.
fn slow(at: u32, n: u32) -> f32 { let t = 1.0 - (at as f32 / n as f32).min(1.0); 1.0 - t * t * t }
/// Size of the `k`th picture of a page opened `open` pictures ago: one after the other, each a little too large before it settles.
fn pop(open: u32, k: usize) -> f32 { let t = ((open as f32 - k as f32 * 2.0) / 16.0).clamp(0.0, 1.0) - 1.0; 1.0 + 2.7 * t * t * t + 1.7 * t * t }
fn between(a: [i32; 4], b: [i32; 4], t: f32) -> [i32; 4] { std::array::from_fn(|k| a[k] + ((b[k] - a[k]) as f32 * t).round() as i32) }

/// Over the game: the picture shrinks into a card when a state is saved, and grows out of it when it comes back.
/// Each picture comes with its width.
pub struct Effect { save: bool, slot: usize, before: (Vec<u32>, usize), after: (Vec<u32>, usize), at: u32 }
impl Effect {
    /// Pictures for the card to move, for it to be read, and to leave.
    const MOVE: u32 = 24;
    const STAY: u32 = 80;
    const LEAVE: u32 = 14;
    pub fn saved(slot: usize, shot: (Vec<u32>, usize)) -> Effect { Effect { save: true, slot, before: (vec![], 0), after: shot, at: 0 } }
    /// From the picture that is left to the one of the state.
    pub fn loaded(slot: usize, mut before: (Vec<u32>, usize), after: (Vec<u32>, usize)) -> Effect { tint(&mut before.0, 0, 128); Effect { save: false, slot, before, after, at: 0 } }
    /// The game waits until its picture is there.
    pub fn holds(&self) -> bool { !self.save && self.at < Self::MOVE }
    /// Over a finished picture, `w` dots wide; false once it is over.
    pub fn draw(&mut self, dots: &mut [u32], w: usize) -> bool {
        let (wide, h) = (w as i32, (dots.len() / w) as i32);
        let size = (h / 240).max(1);
        let color = CARD[self.slot % SLOTS];
        // The name goes below the card.
        let name = trf!("ETAT {} {}", "STATE {} {}", self.slot + 1, if self.save { tr("SAUVE", "SAVED") } else { tr("CHARGE", "LOADED") });
        let cw = (name.len() as i32 * 8 + 28) * size;
        let (bar, ch) = (16 * size, cw * h / wide);
        let away = slow((self.at + 1).saturating_sub(Self::MOVE + Self::STAY), Self::LEAVE);
        let x = wide - cw - 8 * size + (away * (cw + 12 * size) as f32) as i32;
        let (full, card) = ([0, 0, wide, h], [x, h - ch - bar - 8 * size, cw, ch]);
        let t = slow(self.at, Self::MOVE);
        let place = if self.save { between(full, card, t) } else { between(card, full, t * t) };
        if self.holds() {
            paste(dots, w, full, &self.before.0, self.before.1);
        }
        if self.save || self.holds() {
            let [x, y, cw, ch] = place;
            let edge = 2 * size;
            fill(dots, w, x - edge, y - edge, cw + 2 * edge, ch + 2 * edge, color);
            paste(dots, w, place, &self.after.0, self.after.1);
        }
        if !self.holds() && self.at >= Self::MOVE * 2 / 3 {
            let (x, y) = (card[0] - 2 * size, h - bar - 8 * size);
            fill(dots, w, x, y, cw + 4 * size, bar, color);
            fill(dots, w, x + 2 * size, y + 2 * size, cw, bar - 4 * size, BLACK);
            for (k, c) in name.chars().enumerate() { letter(dots, w, x + (8 + k as i32 * 8) * size, y + 4 * size, fold(c), WHITE, size); }
        }
        // A single soft flash.
        let flash = if self.save { 8u32.saturating_sub(self.at) * 14 } else { 0 };
        if flash > 0 { share(dots, w, |_, part| tint(part, WHITE, flash)); }
        self.at += 1;
        self.at < Self::MOVE + Self::STAY + Self::LEAVE
    }
}

/// Choice of a place for a state, over a paused game: cards that slide, the chosen one in front.
struct Picker { save: bool, at: usize, /** Where the cards are, on their way to `at`. */ glide: f32, tick: u32, refused: u32 }
impl Picker {
    fn new(save: bool, at: usize) -> Picker { Picker { save, at, glide: at as f32, tick: 0, refused: 0 } }
    /// The place chosen, or none to leave.
    fn update(&mut self, i: &Input, slots: &Slots) -> Option<Option<usize>> {
        self.tick += 1;
        self.refused = self.refused.saturating_sub(1);
        self.glide += (self.at as f32 - self.glide) * 0.25;
        if i.back { return Some(None); }
        if i.ok { if self.save || slots[self.at].is_some() { return Some(Some(self.at)); } self.refused = 16; }
        if i.right && self.at + 1 < SLOTS { self.at += 1; } else if i.left && self.at > 0 { self.at -= 1; }
        None
    }
    fn draw(&self, s: &mut Screen, slots: &Slots, shape: (usize, usize)) {
        for (y, h) in [(36, 26), (288, 48)] { rect(s, 0, y, W as i32, h, BLACK); rect(s, 0, y, W as i32, 1, CARD[self.at]); rect(s, 0, y + h - 1, W as i32, 1, CARD[self.at]); }
        middle(s, 320, 45, if self.save { tr("SAUVER L'ETAT", "SAVE STATE") } else { tr("CHARGER L'ETAT", "LOAD STATE") }, WHITE);
        // The farthest first: those in front cover them.
        let mut order: Vec<usize> = (0..SLOTS).collect();
        order.sort_by(|&a, &b| (b as f32 - self.glide).abs().total_cmp(&(a as f32 - self.glide).abs()));
        let high = 168.0;
        let wide = high * shape.0 as f32 / shape.1 as f32;
        for k in order {
            let d = k as f32 - self.glide;
            let near = 1.0 - d.abs().min(1.0);
            let grow = 0.52 + 0.48 * near - 0.05 * (d.abs() - 1.0).clamp(0.0, 3.0);
            // They come up one after the other; an empty one shakes its head.
            let up = (240.0 * (1.0 - slow(self.tick.saturating_sub(k as u32 * 3), 18))) as i32;
            let shake = if k == self.at && self.refused > 0 { [0, 4, 0, -4][self.refused as usize % 4] } else { 0 };
            let side = d.clamp(-1.0, 1.0) * wide * 0.78 + (d - d.clamp(-1.0, 1.0)) * wide * 0.4;
            let (w, h) = ((wide * grow) as i32, (high * grow) as i32);
            let (x, y) = (320 + side as i32 - w / 2 + shake, 174 - h / 2 + up);
            let edge = if near > 0.5 { 3 } else { 1 };
            rect(s, x - edge, y - edge, w + 2 * edge, h + 2 * edge, blend(EDGE, CARD[k], (near * 256.0) as u32));
            match &slots[k] {
                Some(l) => paste(s, PW, [x, y, w, h].map(|v| v * D), &l.shot, l.wide),
                None => { rect(s, x, y, w, h, PANEL); middle(s, x + w / 2, y + h / 2 - 4, tr("VIDE", "EMPTY"), GREY); }
            }
            let dark = ((1.0 - near) * 130.0) as u32;
            shade(s, [x, y, w, h].map(|v| v * D), dark);
            rect(s, x, y, 14, 14, CARD[k]);
            glyph(s, x + 3, y + 3, b'1' + k as u8, BLACK, 1);
        }
        middle(s, 320, 296, &slots[self.at].as_ref().map_or(tr("EMPLACEMENT VIDE", "EMPTY SLOT").into(), |l| ago(l.age)), WHITE);
        for k in 0..SLOTS { let on = k == self.at; rect(s, 320 - SLOTS as i32 * 6 + k as i32 * 12 + 2, 309, 8, 3, if on { CARD[k] } else { EDGE }); }
        middle(s, 320, 319, if self.save { tr("ENTREE:SAUVER ICI  ECHAP:RETOUR", "ENTER:SAVE HERE  ESC:BACK") } else { tr("ENTREE:CHARGER  ECHAP:RETOUR", "ENTER:LOAD  ESC:BACK") }, GREY);
    }
}
/// The picture of a game among the menus.
pub fn picture(s: &mut Screen, from: &Source, (x, y, w, h): (usize, usize, usize, usize), dark: bool) {
    let d: Vec<u32> = (0..from.w * from.h).map(|k| { let c = from.small(k % from.w, k / from.w, from.w, from.h); if dark { c >> 2 & 0x3F3F3F } else { c } }).collect();
    paste(s, PW, [x, y, w, h].map(|v| (v * DOTS) as i32), &d, from.w);
}

/// Centred window; returns where the values end, and the first line.
fn menu(s: &mut Screen, title: &str, lines: &[(String, String)], at: usize, tick: u32) -> (i32, i32) {
    let (w, h) = (336, 44 + lines.len() as i32 * 16);
    let (x, y) = ((W as i32 - w) / 2, (H as i32 - h) / 2);
    panel(s, x, y, w, h, GREY);
    middle(s, 320, y + 12, &fitted(title, 38, Some(tick)), GOLD);
    for (k, (name, value)) in lines.iter().enumerate() {
        let (ly, on) = (y + 32 + k as i32 * 16, k == at);
        if on { rect(s, x + 6, ly - 4, w - 12, 16, EDGE); if tick / 16 % 4 != 3 { glyph(s, x + 12, ly, ARROW, GOLD, 1); } }
        let c = if on { WHITE } else { PALE };
        text(s, x + 26, ly, name, c);
        text(s, x + w - 14 - value.chars().count() as i32 * 8, ly, value, c);
    }
    (x + w - 14, y + 32)
}

/// The achievements of the game by their badges: in grey until they are won.
struct Trophies { at: usize, tick: u32, /** Pictures since it opened. */ open: u32, glide: f32 }
impl Trophies {
    const WIDE: usize = 7;
    fn draw(&self, s: &mut Screen, book: &Book, art: &Pictures) {
        let Some(chosen) = book.list.get(self.at) else { return };
        let picture = |name: &str| art.get(name).and_then(|p| p.as_ref());
        shade(s, [0, 0, PW as i32, PH as i32], 120);
        let from = self.glide.floor() as usize * Self::WIDE;
        for k in (from..(from + 4 * Self::WIDE).min(book.list.len())).filter(|&k| k != self.at).chain([self.at]) {
            let (t, on) = (&book.list[k], k == self.at);
            let grow = if on { (slow(self.tick, 10) * 9.0) as i32 } else { 0 };
            // Badges are 64 dots wide: twice that keeps them sharp.
            let (x, y) = ((72 + (k % Self::WIDE) as i32 * 72) * D, 58 * D + (((k / Self::WIDE) as f32 - self.glide) * 72.0 * D as f32) as i32);
            let size = ((64 * D + 2 * grow) as f32 * pop(self.open, k - from)) as i32;
            if size < 8 { continue; }
            let (x, y) = (x + 32 * D - size / 2, y + 32 * D - size / 2);
            let edge = if on { 6 } else { 3 };
            let light = blend(if t.got { GOLD } else { GREY }, WHITE, if on { (70.0 + 70.0 * (self.tick as f32 * 0.08).sin()) as u32 } else { 0 });
            fill(s, PW, x - edge, y - edge, size + 2 * edge, size + 2 * edge, if on || t.got { light } else { EDGE });
            match picture(&t.badge) {
                Some((w, d)) if t.got => paste(s, PW, [x, y, size, size], d, *w),
                Some((w, d)) => { let grey: Vec<u32> = d.iter().map(|c| ((c >> 16 & 255) * 2 + (c >> 8 & 255) * 5 + (c & 255)) / 16 * 0x010101).collect(); paste(s, PW, [x, y, size, size], &grey, *w); }
                None => { fill(s, PW, x, y, size, size, PANEL); letter(s, PW, x + size / 4, y + size / 4, STAR, if t.got { GOLD } else { EDGE }, size / 16); }
            }
        }
        // The game and how much of it is done, over the top of the badges.
        let (got, all) = (book.got(), book.list.len());
        let points = |won: bool| book.list.iter().filter(|t| t.got || !won).map(|t| t.points).sum::<u32>();
        rect(s, 0, 0, W as i32, 50, BLACK);
        rect(s, 0, 50, W as i32, 1, GOLD);
        if let Some((w, d)) = picture(&book.icon) { paste(s, PW, [8, 6, 38, 38].map(|v| v * D), d, *w); }
        text(s, 56, 8, &fitted(&book.title, 70, Some(self.tick)), GOLD);
        text(s, 56, 21, &trf!("{got} SUCCES SUR {all}   {} POINTS SUR {}", "{got} OF {all} ACHIEVEMENTS   {} OF {} POINTS", points(true), points(false)), PALE);
        round(s, 56, 35, 572, 8, 4, EDGE);
        if got > 0 { round(s, 56, 35, (572.0 * got as f32 / all as f32 * slow(self.open, 60)).max(8.0) as i32, 8, 4, GOLD); }
        // The chosen one, below.
        rect(s, 0, 276, W as i32, 84, BLACK);
        rect(s, 0, 276, W as i32, 1, GOLD);
        text(s, 16, 285, &fitted(&chosen.title, 58, Some(self.tick)), if chosen.got { GOLD } else { WHITE });
        let points = format!("{} POINTS", chosen.points);
        text(s, W as i32 - 16 - points.len() as i32 * 8, 285, &points, PALE);
        for (k, l) in wrapped(&chosen.text, 76).iter().take(3).enumerate() { text(s, 16, 301 + k as i32 * 12, l, PALE); }
        let measured = chosen.trigger.as_ref().and_then(|t| t.measured).filter(|m| m.1 > 0 && !chosen.got);
        let state = match measured { _ if chosen.got => tr("GAGNE", "WON").into(), Some((n, of)) => trf!("{} SUR {of}", "{} OF {of}", n.min(of)), None if chosen.trigger.is_none() => tr("NON PRIS EN CHARGE", "NOT SUPPORTED").into(), None => tr("A GAGNER", "TO WIN").to_string() };
        text(s, 16, 345, &state, if chosen.got { GOLD } else { GREY });
        if let Some((n, of)) = measured { let x = 28 + state.len() as i32 * 8; let w = 624 - x; round(s, x, 345, w, 7, 3, EDGE); let full = (w as u64 * n.min(of) as u64 / of as u64) as i32; if full > 5 { round(s, x, 345, full, 7, 3, 0x4FB860); } }
    }
}

/// The cheat codes of the game.
#[derive(Default)]
struct Codes { at: usize, /** The code and the name being typed. */ new: Option<[String; 2]>, wrong: bool, /** The collection is being asked. */ busy: bool, /** What it said. */ said: String }
impl Codes {
    /// Lines on the screen.
    const TALL: usize = 14;
    /// True once left.
    fn update(&mut self, i: &Input, l: &mut Vec<Cheat>, advance: bool) -> bool {
        if let Some(new) = &mut self.new {
            if i.back { *self = Codes { at: l.len(), ..Codes::default() }; return false; }
            if let Some(f) = new.get_mut(self.at) {
                if i.erase { f.pop(); }
                let most = [400, 40][self.at];
                f.extend(i.text.chars().filter(|c| self.at == 1 || *c != ' ' || advance).take(most - f.chars().count().min(most)));
            }
            if !i.ok { self.at = step(self.at, 3, i); }
            else if self.at < 2 { self.at += 1; }
            else if cheats::decode(&cheats::tidy(&new[0]), advance).is_none_or(|w| w == Default::default()) { (self.at, self.wrong) = (0, true); }
            else {
                l.push(Cheat { code: cheats::tidy(&new[0]), name: new[1].trim().into(), on: true });
                *self = Codes { at: l.len() - 1, ..Codes::default() };
            }
            return false;
        }
        if i.back { return true; }
        if self.at == l.len() + 1 { if i.ok && !self.busy { (self.busy, self.said) = (true, String::new()); } }
        else if self.at == l.len() { if i.ok { *self = Codes { new: Some(Default::default()), ..Codes::default() }; return false; } }
        else if i.erase || i.key == Some(0x2E) { l.remove(self.at); }
        else if i.ok || i.left || i.right { l[self.at].on ^= true; }
        let last = l.len() + 1;
        self.at = if i.page_down { (self.at + Self::TALL).min(last) } else if i.page_up { self.at.saturating_sub(Self::TALL) } else { step(self.at.min(last), last + 1, i) };
        false
    }
    fn draw(&self, s: &mut Screen, l: &[Cheat], advance: bool, tick: u32) {
        if let Some(new) = &self.new {
            let field = |k: usize| { let t = format!("{}{}", new[k], if self.at == k && tick / 20 % 2 == 0 { "_" } else { "" }); let n = t.chars().count(); t.chars().skip(n.saturating_sub(26)).collect::<String>() };
            menu(s, tr("NOUVEAU CODE", "NEW CODE"), &[("CODE".into(), field(0)), (tr("NOM", "NAME").into(), field(1)), (tr("AJOUTER", "ADD").into(), String::new())], self.at, tick);
            if self.wrong { middle(s, 320, 120, tr("CE CODE N'EST PAS VALABLE", "THIS CODE IS NOT VALID"), GOLD); }
            for (k, t) in if advance { ["CODE BREAKER: 82025838 03E7", "GAMESHARK, ACTION REPLAY: 12345678 9ABCDEF0", tr("ADRESSE ET VALEUR: 02025838:03E7", "ADDRESS AND VALUE: 02025838:03E7"), tr("PLUSIEURS LIGNES: LES SEPARER PAR +", "SEVERAL LINES: PUT + BETWEEN THEM")] }
                else { ["GAME GENIE: 123-456  123-456-789", "GAMESHARK: 0103A1C0", tr("ADRESSE ET VALEUR: C0A1:03", "ADDRESS AND VALUE: C0A1:03"), tr("PLUSIEURS CODES ENSEMBLE: 123-456+789-ABC", "SEVERAL CODES TOGETHER: 123-456+789-ABC")] }.into_iter().enumerate() { middle(s, 320, 236 + k as i32 * 14, t, PALE); }
            return;
        }
        let mut lines: Vec<_> = l.iter().enumerate().map(|(k, c)| {
            let state = if cheats::decode(&c.code, advance).is_none() { tr("ILLISIBLE", "UNREADABLE") } else if c.on { tr("ACTIF", "ON") } else { tr("ARRETE", "OFF") };
            (fitted(if c.name.is_empty() { &c.code } else { &c.name }, 27, (k == self.at).then_some(tick)), state.to_string())
        }).collect();
        lines.push((tr("AJOUTER UN CODE", "ADD A CODE").into(), String::new()));
        lines.push((tr("CHERCHER SUR INTERNET", "SEARCH THE INTERNET").into(), if self.busy { ".".repeat(tick as usize / 16 % 4) } else { String::new() }));
        let from = (self.at + 1).saturating_sub(Self::TALL);
        menu(s, tr("CODES DE TRICHE", "CHEAT CODES"), &lines[from..lines.len().min(from + Self::TALL)], self.at - from, tick);
        if let Some(c) = l.get(self.at) {
            middle(s, 320, 326, &fitted(&c.code, 40, Some(tick)), GOLD);
            middle(s, 320, 342, tr("ENTREE:ACTIVER OU ARRETER  SUPPR:EFFACER  ECHAP:RETOUR", "ENTER:ON OR OFF  DEL:DELETE  ESC:BACK"), PALE);
        } else { middle(s, 320, 334, if self.at > l.len() && self.said.is_empty() { tr("LES CODES CONNUS DE CE JEU, SUR GITHUB (LIBRETRO)", "THE KNOWN CODES OF THIS GAME, ON GITHUB (LIBRETRO)") } else { &self.said }, PALE); }
    }
}

#[derive(PartialEq, Debug)]
pub enum Choice { Stay, /** Codes of the game are wanted: `found` brings them. */ Find, Resume, Save(usize), Load(usize), Reset, Quit }
/// Menu shown over a paused game.
pub struct Pause { at: usize, settings: Option<Settings>, picker: Option<Picker>, trophies: Option<Trophies>, codes: Option<Codes>, slots: Slots, slot: usize, from_launcher: bool, /** Cheat codes of the game. */ pub cheats: Vec<Cheat>, /** It is one of the GBA. */ advance: bool }
impl Pause {
    /// `slot`: the last place used.
    pub fn new(from_launcher: bool, slots: Slots, slot: usize, cheats: Vec<Cheat>, advance: bool) -> Pause { Pause { at: 0, settings: None, picker: None, trophies: None, codes: None, slots, slot, from_launcher, cheats, advance } }
    /// What the collection answered: the codes that were not there yet, turned off.
    pub fn found(&mut self, r: Result<Vec<Cheat>, String>) {
        let had = self.cheats.len();
        let said = match r {
            Ok(l) => {
                for c in l { if !self.cheats.iter().any(|o| o.code == c.code) { self.cheats.push(c); } }
                trf!("{} CODES AJOUTES, TOUS ARRETES", "{} CODES ADDED, ALL OFF", self.cheats.len() - had)
            }
            Err(why) => why,
        };
        if let Some(c) = &mut self.codes {
            if c.new.is_none() { if self.cheats.len() > had { c.at = had; } else if c.at >= had { c.at = had + 1; } }
            (c.busy, c.said) = (false, said);
        }
    }
    pub fn update(&mut self, i: &Input, c: &mut Config, book: &Book) -> Choice {
        if let Some(p) = &mut self.settings { if p.update(i, c) { self.settings = None; } return Choice::Stay; }
        if let Some(p) = &mut self.codes {
            let busy = p.busy;
            if p.update(i, &mut self.cheats, self.advance) { self.codes = None; return Choice::Stay; }
            return if p.busy && !busy { Choice::Find } else { Choice::Stay };
        }
        if let Some(t) = &mut self.trophies {
            t.tick += 1;
            let (at, last) = (t.at, book.list.len().saturating_sub(1));
            t.at = if i.page_down { (at + 3 * Trophies::WIDE).min(last) } else if i.page_up { at.saturating_sub(3 * Trophies::WIDE) } else { walk(at.min(last), last + 1, Trophies::WIDE, i) };
            t.open += 1;
            t.glide += (first(t.at, last + 1, Trophies::WIDE) as f32 - t.glide) * 0.25;
            if t.at != at { t.tick = 0; }
            if i.back { self.trophies = None; }
            return Choice::Stay;
        }
        if let Some(p) = &mut self.picker {
            let save = p.save;
            return match p.update(i, &self.slots) {
                None => Choice::Stay,
                Some(None) => { self.picker = None; Choice::Stay }
                Some(Some(k)) => if save { Choice::Save(k) } else { Choice::Load(k) },
            };
        }
        if i.back { return Choice::Resume; }
        if i.ok {
            match self.at {
                0 => return Choice::Resume,
                1 | 2 => { self.picker = Some(Picker::new(self.at == 1, self.slot)); return Choice::Stay; }
                3 => { if !book.list.is_empty() { self.trophies = Some(Trophies { at: 0, tick: 0, open: 0, glide: 0.0 }); } }
                4 => { self.codes = Some(Codes::default()); return Choice::Stay; }
                5 => self.settings = Some(Settings::new()),
                6 => return Choice::Reset,
                _ => return Choice::Quit,
            }
        }
        self.at = step(self.at, 8, i);
        Choice::Stay
    }
    /// Pictures to look for: the badges on the screen and just below.
    pub fn wanted(&self, book: &Book) -> Vec<String> {
        let Some(t) = &self.trophies else { return vec![] };
        let from = first(t.at, book.list.len(), Trophies::WIDE) * Trophies::WIDE;
        [&book.icon].into_iter().chain(book.list.iter().skip(from).take(4 * Trophies::WIDE).map(|t| &t.badge)).cloned().collect()
    }
    /// Over the picture of the game, `shape` dots large.
    pub fn draw(&self, s: &mut Screen, c: &Config, title: &str, shape: (usize, usize), (book, badges): (&Book, &Pictures), tick: u32) {
        if let Some(p) = &self.settings { return p.draw(s, c, tick); }
        if let Some(p) = &self.codes { return p.draw(s, &self.cheats, self.advance, tick); }
        if let Some(p) = &self.picker { return p.draw(s, &self.slots, shape); }
        if let Some(t) = &self.trophies { return t.draw(s, book, badges); }
        let won = if c.token.is_empty() { tr("NON CONNECTE", "NOT CONNECTED").into() } else if book.list.is_empty() { tr("AUCUN", "NONE").into() } else { format!("{}/{}", book.got(), book.list.len()) };
        let on = match self.cheats.iter().filter(|c| c.on).count() { 0 => String::new(), n => trf!("{n} ACTIF{}", "{n} ON{}", if n > 1 && !lang::english() { "S" } else { "" }) };
        let quit = if self.from_launcher { tr("RETOUR AU LANCEUR", "BACK TO THE LAUNCHER") } else { tr("QUITTER", "QUIT") };
        let lines = [(tr("REPRENDRE", "RESUME"), ""), (tr("SAUVER L'ETAT", "SAVE STATE"), "F5"), (tr("CHARGER L'ETAT", "LOAD STATE"), "F7"), (tr("SUCCES", "ACHIEVEMENTS"), won.as_str()), (tr("CODES DE TRICHE", "CHEAT CODES"), on.as_str()), (tr("REGLAGES", "SETTINGS"), ""), (tr("RECOMMENCER", "RESTART"), ""), (quit, "")].map(|l| (l.0.to_string(), l.1.to_string()));
        menu(s, title, &lines, self.at, tick);
        middle(s, 320, 280, tr("EN JEU, TENIR TAB: AVANCE RAPIDE", "IN GAME, HOLD TAB: FAST FORWARD"), PALE);
        middle(s, 320, 296, tr("TENIR RETOUR ARRIERE: REVENIR EN ARRIERE", "HOLD BACKSPACE: REWIND"), PALE);
    }
}

/// A handheld console drawn around the place of its picture, which is returned. `on`: its light.
fn handheld(s: &mut Screen, kind: u8, on: bool) -> (usize, usize, usize, usize) {
    let dark = 0x26242C;
    let cross = |s: &mut Screen, x: i32, y: i32, r: i32| { rect(s, x - r, y - r / 3, 2 * r, 2 * (r / 3) + 1, dark); rect(s, x - r / 3, y - r, 2 * (r / 3) + 1, 2 * r, dark); };
    let button = |s: &mut Screen, x: i32, y: i32, r: i32, c: u32| { round(s, x - r, y - r + 1, 2 * r, 2 * r, r, dark); round(s, x - r, y - r, 2 * r, 2 * r, r, c); };
    if kind == 2 {
        for x in [326, 562] { round(s, x, 92, 56, 20, 8, 0x8A88C8); }
        round(s, 312, 98, 320, 190, 30, 0x3E3A80);
        round(s, 312, 98, 320, 186, 30, 0x5F5AB4);
        round(s, 345, 106, 254, 174, 8, 0x17161E);
        cross(s, 328, 170, 11);
        button(s, 619, 160, 7, 0xB8B6DC); button(s, 609, 180, 7, 0xB8B6DC);
        for y in [206, 218] { round(s, 321, y, 14, 5, 2, 0x8A88C8); }
        for k in 0..4 { rect(s, 606, 210 + k * 5, 16, 2, 0x3E3A80); }
        rect(s, 626, 130, 2, 6, if on { 0x60F060 } else { dark });
        return (352, 113, 240, 160);
    }
    let (body, shade, ink) = if kind == 1 { (0x7A4FC0, 0x4F2F88, 0xE8E0F8) } else { (0xC9C6BE, 0x94918A, 0x303878) };
    round(s, 372, 46, 200, 272, 12, shade);
    round(s, 372, 46, 200, 268, 12, body);
    round(s, 382, 56, 180, 166, 8, if kind == 1 { 0x1C1A24 } else { 0x5A5868 });
    if kind == 0 { rect(s, 392, 59, 160, 1, 0x8A2048); rect(s, 392, 61, 160, 1, 0x303878); }
    rect(s, 385, 120, 4, 4, if on { 0xF03030 } else { dark });
    let name = "GB RECOMP";
    for (k, c) in name.chars().enumerate() { glyph(s, 392 + k as i32 * 8, 228, c as u8, if kind == 1 && k > 2 { CARD[k % SLOTS] } else { ink }, 1); }
    cross(s, 410, 266, 17);
    let (a, small) = if kind == 1 { (0x3A3846, 0x3A3846) } else { (0xA02860, 0x77757C) };
    button(s, 548, 256, 10, a); button(s, 520, 268, 10, a);
    for x in [446, 474] { round(s, x, 298, 20, 6, 3, small); }
    for k in 0..5 { rect(s, 522 + k * 8, 286 + k, 3, 18, shade); }
    (392, 64, 160, 144)
}

pub struct Game {
    pub entry: Entry,
    /// Has a saved state: only known for the selected game.
    pub state: bool,
}
#[derive(Clone, Copy)]
enum Action { Play, Resume, Star, Mods }

enum View { List, Actions(usize), Settings(Settings), /** An empty page: the answer is awaited. */ Mods { page: Mods, at: usize, /** The one of the mod asked for. */ picture: String, /** Where it was opened from. */ back: Option<Box<View>> }, Disk { at: usize, room: Room }, Folder { path: PathBuf, list: Vec<String>, at: usize } }
/// Mods to choose from are shown side by side; anything else is a list beside what it is about.
fn grid(p: &Mods) -> bool { p.list.first().is_some_and(|i| matches!(i.pick, Pick::Ask(Ask::Files(..)))) }
/// A text on lines of 39 letters: how many fit on the screen, and all of them.
const READ: usize = 21;
fn told(t: &str) -> Vec<String> { t.lines().flat_map(|l| if l.trim().is_empty() { vec![String::new()] } else { wrapped(l, 39) }).collect() }
/// `Play`: from its saved state or not.
#[derive(PartialEq, Debug)]
pub enum Order { Nothing, Play(Entry, bool), Ask(Entry, Ask), Rescan, /** Pictures are to take less than this. */ Tidy(u64), Quit }

const TABS: usize = 6;
fn tabs() -> [(&'static str, u32); TABS] { [(tr("TOUS", "ALL"), PALE), ("GB", CONSOLE[0]), ("GBC", CONSOLE[1]), ("GBA", CONSOLE[2]), (tr("FAVORIS", "FAVORITES"), GOLD), (tr("RECENTS", "RECENT"), 0x35B8C8)] }
/// Covers side by side, then pictures of mods.
const COLUMNS: usize = 3;
const MODS: usize = 5;
/// Colours of a few places of a picture, for the background: 4 across, 3 down.
type Mood = [[f32; 3]; 12];
fn mood(p: Option<&(usize, Vec<u32>)>, color: u32) -> Mood {
    std::array::from_fn(|k| {
        let mut sum = [0.0; 3];
        for n in 0..64 {
            let c = p.map_or(color, |(w, d)| { let h = d.len() / w; d[((k / 4 * 8 + n / 8) * h / 24) * w + (k % 4 * 8 + n % 8) * w / 32] });
            for (q, s) in sum.iter_mut().enumerate() { *s += (c >> (16 - q * 8) & 255) as f32; }
        }
        // Without a cover, the light comes from the top.
        let light = if p.is_some() { 0.42 } else { [0.34, 0.2, 0.1][k / 4] } / 64.0;
        sum.map(|s| s * light + 9.0)
    })
}
/// The background, from one row of dots to another.
fn wash(s: &mut Screen, m: &Mood, from: usize, to: usize) {
    let between = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] { std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t) };
    // By squares of 4 dots: no one sees them.
    for (y, rows) in s[from * PW..to * PW].chunks_mut(PW * 4).enumerate() {
        let v = ((from + y * 4) as f32 / PH as f32 * 3.0 - 0.5).clamp(0.0, 2.0);
        let j = (v as usize).min(1);
        let line: [[f32; 3]; 4] = std::array::from_fn(|i| between(m[j * 4 + i], m[j * 4 + 4 + i], v - j as f32));
        let (first, rest) = rows.split_at_mut(PW);
        for (x, o) in first.chunks_mut(4).enumerate() {
            let u = (x as f32 * 16.0 / PW as f32 - 0.5).clamp(0.0, 3.0);
            let i = (u as usize).min(2);
            let c = between(line[i], line[i + 1], u - i as f32);
            o.fill((c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32);
        }
        for r in rest.chunks_mut(PW) { r.copy_from_slice(first); }
    }
}
/// Words on lines of `n` letters at most.
fn wrapped(t: &str, n: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for w in t.split_whitespace() {
        match out.last_mut() { Some(l) if l.chars().count() + 1 + w.chars().count() <= n => { l.push(' '); l.push_str(w); } _ => out.push(w.chars().take(n).collect()) }
    }
    out
}
/// A game without a cover: its cartridge, in dots.
fn cartridge(s: &mut Screen, [x, y, w, h]: [i32; 4], kind: usize, name: &str) {
    // Those of the GBA are wide.
    let (ch, body, ink) = if kind == 2 { (h * 7 / 10, 0x4A4A58, 0x6C6C7E) } else if kind == 1 { (h, 0x5A4A8A, 0x7C6CB0) } else { (h, 0x8E8C88, 0xB4B2AC) };
    let cw = if kind == 2 { w } else { w * 9 / 10 };
    let (x, y) = (x + (w - cw) / 2, y + (h - ch) / 2);
    curved(s, [x, y, cw, ch], 10, body);
    for k in 0..4 { fill(s, PW, x + cw / 4, y + 5 + k * 4, cw / 2, 2, ink); }
    let (lx, ly, lw, lh) = (x + 10, y + 24, cw - 20, ch - 36);
    // Too small to be read while it comes.
    if lh < 32 || lw < 32 { return; }
    curved(s, [lx, ly, lw, lh], 6, 0xF0EEE6);
    fill(s, PW, lx, ly + 6, lw, 5, CONSOLE[kind]);
    let lines = wrapped(name.split(" (").next().unwrap_or(name), (lw as usize / 16).max(1));
    let n = lines.len().min((lh as usize - 14) / 18);
    let top = ly + 12 + (lh - 14 - n as i32 * 18) / 2;
    for (k, l) in lines.iter().take(n).enumerate() {
        let left = lx + (lw - l.chars().count() as i32 * 16) / 2;
        for (i, c) in l.chars().enumerate() { letter(s, PW, left + i as i32 * 16, top + k as i32 * 18, fold(c), 0x20222C, 2); }
    }
}
/// A picture as large as its place allows, over its shadow, in dots.
fn framed(s: &mut Screen, [x, y, w, h]: [i32; 4], (pw, d): &(usize, Vec<u32>), edge: Option<u32>) {
    let (pw, ph) = (*pw as i32, (d.len() / pw) as i32);
    let (fw, fh) = if pw * h > ph * w { (w, (ph * w / pw).max(1)) } else { ((pw * h / ph).max(1), h) };
    let (x, y) = (x + (w - fw) / 2, y + (h - fh) / 2);
    shade(s, [x + 5, y + 6, fw, fh], 120);
    if let Some(c) = edge { fill(s, PW, x - 4, y - 4, fw + 8, fh + 8, c); }
    paste(s, PW, [x, y, fw, fh], d, pw as usize);
}

pub struct Launcher {
    pub cfg: Config, pub games: Vec<Game>,
    /// Folder of all that is kept, and what is left on its disk.
    pub home: PathBuf, pub free: u64,
    /// Asked once already whether to delete; first line of the text shown.
    sure: bool, read: usize,
    /// Games of the current tab that match the search.
    shown: Vec<usize>, at: usize, tab: usize, search: String,
    view: View, pub status: String, pub tick: u32,
    /// Ticks since the selection last moved.
    pub still: u32,
    /// Pictures since the tab, or the page of mods, was opened.
    open: u32,
    /// First rows shown, games then mods, on their way.
    slide: f32, turn: f32,
    mood: Mood,
}
/// Moves among `n` things on lines of `wide`.
fn walk(at: usize, n: usize, wide: usize, i: &Input) -> usize {
    let last = n.saturating_sub(1);
    if i.right { (at + 1).min(last) } else if i.left { at.saturating_sub(1) }
    else if i.down { if at + wide <= last { at + wide } else if at / wide < last / wide { last } else { at } }
    else if i.up { if at >= wide { at - wide } else { at } } else { at }
}
/// First line to show for the selected one to be in the middle of three.
fn first(at: usize, n: usize, wide: usize) -> usize { (at / wide).saturating_sub(1).min(n.div_ceil(wide).saturating_sub(3)) }

fn folders(p: &Path) -> Vec<String> {
    // Without a parent: the drives.
    if p.as_os_str().is_empty() { return ('A'..='Z').map(|d| format!("{d}:\\")).filter(|d| Path::new(d).is_dir()).collect(); }
    let mut l: Vec<String> = std::fs::read_dir(p).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into()).collect();
    l.sort_by_key(|n| n.to_lowercase());
    l.insert(0, "..".into());
    l.insert(0, tr("CHOISIR CE DOSSIER", "CHOOSE THIS FOLDER").into());
    l
}

impl Launcher {
    pub fn new(cfg: Config, games: Vec<Game>) -> Launcher {
        let mut l = Launcher { cfg, games, home: PathBuf::new(), free: 0, sure: false, read: 0, shown: vec![], at: 0, tab: 0, search: String::new(), view: View::List, status: String::new(), tick: 0, still: 0, open: 0, slide: 0.0, turn: 0.0, mood: mood(None, 0) };
        l.filter();
        if l.games.is_empty() { l.browse(); }
        l
    }
    fn browse(&mut self) {
        let path = if self.cfg.dir.is_dir() { self.cfg.dir.clone() } else { PathBuf::new() };
        self.view = View::Folder { list: folders(&path), path, at: 0 };
    }
    pub fn filter(&mut self) {
        let words: Vec<String> = self.search.to_lowercase().split_whitespace().map(String::from).collect();
        let keep = |g: &Game| {
            let name = g.entry.name.to_lowercase();
            words.iter().all(|w| name.contains(w)) && match self.tab { 0 => true, k @ 1..=3 => g.entry.kind as usize == k - 1, 4 => self.cfg.favorites.contains(&g.entry.id()), _ => self.cfg.recents.contains(&g.entry.id()) }
        };
        self.shown = (0..self.games.len()).filter(|&i| keep(&self.games[i])).collect();
        if self.tab == 5 { let r = &self.cfg.recents; let g = &self.games; self.shown.sort_by_cached_key(|&i| { let id = g[i].entry.id(); r.iter().position(|n| *n == id) }); }
        self.at = self.at.min(self.shown.len().saturating_sub(1));
        self.still = 0;
    }
    pub fn selected(&self) -> Option<&Game> { self.shown.get(self.at).map(|&i| &self.games[i]) }
    pub fn selected_mut(&mut self) -> Option<&mut Game> { self.shown.get(self.at).map(|&i| &mut self.games[i]) }
    /// What can be done with a game.
    fn actions(&self, g: &Game) -> Vec<(Action, &'static str)> {
        let mut l = vec![(Action::Play, tr("JOUER", "PLAY"))];
        if g.state { l.push((Action::Resume, tr("REPRENDRE L'ETAT SAUVE", "RESUME SAVED STATE"))); }
        l.push((Action::Star, if self.cfg.favorites.contains(&g.entry.id()) { tr("RETIRER DES FAVORIS", "REMOVE FROM FAVORITES") } else { tr("AJOUTER AUX FAVORIS", "ADD TO FAVORITES") }));
        l.push((Action::Mods, "MODS..."));
        l
    }
    /// What GameBanana answered, unless the player went on to something else.
    pub fn found(&mut self, r: Result<Mods, String>) {
        let View::Mods { page, at, .. } = &mut self.view else { return };
        if !page.list.is_empty() { return; }
        (self.turn, self.open, self.read, self.still) = (0.0, 0, 0, 0);
        match r { Ok(p) => (*page, *at) = (p, 0), Err(why) => { self.leave(); self.status = why; } }
    }
    /// Goes to a page of mods, or of states: back to this one with Escape.
    fn enter(&mut self, page: Mods, picture: String) {
        let back = std::mem::replace(&mut self.view, View::List);
        self.view = View::Mods { page, at: 0, picture, back: (!matches!(back, View::List)).then(|| Box::new(back)) };
        (self.turn, self.open, self.read, self.still, self.sure) = (0.0, 0, 0, 0, false);
    }
    fn leave(&mut self) {
        (self.read, self.sure) = (0, false);
        if let View::Mods { back: Some(b), .. } = std::mem::replace(&mut self.view, View::List) { self.view = *b; }
        let entry = self.selected().map(|g| g.entry.clone());
        match &mut self.view {
            View::Disk { room, .. } => *room = disk::room(&self.home),
            View::Mods { page, at, .. } => {
                // Mods may have come or gone since.
                if let (true, Some(e)) = (page.list.iter().any(|i| i.pick == Pick::Ask(Ask::Mods)), entry) { *page = mods::local(&e, &self.home.join("mods")); *at = (*at).min(page.list.len() - 1); }
                self.turn = first(*at, page.list.len(), MODS) as f32;
            }
            _ => {}
        }
    }
    fn played(&mut self, id: String) {
        self.cfg.recents.retain(|n| *n != id);
        self.cfg.recents.insert(0, id);
        self.cfg.recents.truncate(30);
    }
    /// Pictures to look for, those on the screen and just below, once the player stops there.
    pub fn wanted(&self) -> Vec<String> {
        if let View::Mods { page, at, .. } = &self.view {
            let (from, n) = if grid(page) { (first(*at, page.list.len(), MODS) * MODS, 4 * MODS) } else { (*at, (self.still > 4) as usize) };
            return page.list.iter().skip(from).take(n).map(|i| i.about.picture.clone()).filter(|p| p.starts_with('/') || self.cfg.covers && !p.is_empty()).collect();
        }
        if !self.cfg.covers || self.still < 8 { return vec![]; }
        self.shown.iter().skip(first(self.at, self.shown.len(), COLUMNS) * COLUMNS).take(4 * COLUMNS).map(|&g| self.cover(&self.games[g])).collect()
    }
    fn cover(&self, g: &Game) -> String { format!("{}/{}", g.entry.kind, g.entry.name) }

    pub fn update(&mut self, i: &Input) -> Order {
        self.tick = self.tick.wrapping_add(1);
        self.still = self.still.saturating_add(1);
        self.open = self.open.saturating_add(1);
        self.slide += (first(self.at, self.shown.len(), COLUMNS) as f32 - self.slide) * 0.25;
        if let View::Mods { page, at, .. } = &self.view { self.turn += (first(*at, page.list.len(), MODS) as f32 - self.turn) * 0.25; }
        match &mut self.view {
            View::Settings(p) => {
                // The launcher adds the folder below the shared settings.
                if p.page == Page::Settings && i.menu { self.browse(); return Order::Nothing; }
                if p.page == Page::Settings && p.at == SETTINGS && i.ok { self.view = View::Disk { at: 0, room: disk::room(&self.home) }; (self.open, self.sure) = (0, false); return Order::Nothing; }
                if p.update(i, &mut self.cfg) { self.view = View::List; }
            }
            View::Folder { path, list, at } => {
                let n = list.len();
                if i.back { self.view = View::List; if self.games.is_empty() { return Order::Quit; } return Order::Nothing; }
                if i.page_down { *at = (*at + 10).min(n.saturating_sub(1)); } else if i.page_up { *at = at.saturating_sub(10); } else { *at = step(*at, n, i); }
                if i.ok && n > 0 {
                    let drives = path.as_os_str().is_empty();
                    match (*at, drives) {
                        (0, false) => { self.cfg.dir = path.clone(); self.view = View::List; return Order::Rescan; }
                        (1, false) => *path = path.parent().map(PathBuf::from).unwrap_or_default(),
                        _ => *path = path.join(&list[*at]),
                    }
                    *list = folders(path);
                    *at = 0;
                }
            }
            View::Mods { page, at, picture, .. } => {
                if i.back { self.leave(); return Order::Nothing; }
                let n = page.list.len();
                let Some(item) = page.list.get(*at) else { return Order::Nothing };
                if i.ok {
                    self.status.clear();
                    let picture = if item.about.picture.is_empty() { picture.clone() } else { item.about.picture.clone() };
                    let entry = self.shown.get(self.at).map(|&k| self.games[k].entry.clone());
                    match (item.pick.clone(), entry) {
                        (Pick::Delete(_), _) if !self.sure => self.sure = true,
                        (Pick::Delete(list), _) => {
                            (self.sure, self.read, self.still) = (false, 0, 0);
                            match disk::remove(&self.home, &list) { Err(why) => self.status = why, Ok(()) => { page.list.remove(*at); *at = (*at).min(n.saturating_sub(2)); if n == 1 { self.leave(); } } }
                        }
                        (Pick::Play(patch), Some(mut e)) => { self.view = View::List; self.played(e.id()); e.patch = Some(patch); return Order::Play(e, false); }
                        (Pick::Ask(ask), Some(e)) => { self.enter(Mods { title: "GAMEBANANA".into(), list: vec![] }, picture); return Order::Ask(e, ask); }
                        (Pick::Manage, Some(e)) => { let page = disk::mods(&self.home, Some(&e.id())); if !page.list.is_empty() { self.enter(page, picture); } }
                        _ => self.leave(),
                    }
                    return Order::Nothing;
                }
                let last = *at;
                let long = told(&item.about.text).len().saturating_sub(READ);
                let wide = if grid(page) { MODS } else { 1 };
                // A long text turns its pages; a short one leaves them to the list.
                if long > 0 && (i.page_down || i.page_up) { self.read = if i.page_down { (self.read + READ - 3).min(long) } else { self.read.saturating_sub(READ - 3) }; }
                else { *at = if i.page_down { (*at + 3 * MODS).min(n - 1) } else if i.page_up { at.saturating_sub(3 * MODS) } else { walk(*at, n, wide, i) }; }
                if *at != last { (self.still, self.read, self.sure) = (0, 0, false); }
            }
            View::Disk { at, room } => {
                if i.back { self.view = View::List; return Order::Tidy(self.cfg.most()); }
                let last = *at;
                if *at == 1 && (i.ok || i.left || i.right) { self.cfg.room = turn(self.cfg.room, LIMITS.len(), i.left); }
                else if i.ok {
                    self.status.clear();
                    match *at {
                        0 if room[0].0 > 0 && !self.sure => self.sure = true,
                        0 => { self.sure = false; room[0] = (0, 0); return Order::Tidy(0); }
                        k @ 2..=3 => {
                            let page = if k == 2 { disk::mods(&self.home, None) } else { disk::states(&self.home) };
                            if page.list.is_empty() { self.status = tr("RIEN A SUPPRIMER", "NOTHING TO DELETE").into(); } else { self.enter(page, String::new()); }
                        }
                        _ => {}
                    }
                    return Order::Nothing;
                }
                *at = step(*at, 5, i);
                if *at != last { self.sure = false; }
            }
            View::Actions(k) => {
                let k = *k;
                let Some(g) = self.selected() else { self.view = View::List; return Order::Nothing };
                let list = self.actions(g);
                let (id, entry) = (g.entry.id(), g.entry.clone());
                self.view = if i.back || i.ok { View::List } else { View::Actions(step(k, list.len(), i)) };
                if i.ok {
                    let action = list[k.min(list.len() - 1)].0;
                    match action {
                        Action::Play | Action::Resume => {
                            self.played(id);
                            return Order::Play(entry, matches!(action, Action::Resume));
                        }
                        Action::Mods => { let page = mods::local(&entry, &self.home.join("mods")); self.enter(page, String::new()); }
                        Action::Star => {
                            if self.cfg.favorites.contains(&id) { self.cfg.favorites.retain(|n| *n != id); } else { self.cfg.favorites.push(id); }
                            self.filter();
                        }
                    }
                }
            }
            View::List => {
                let (at, tab) = (self.at, self.tab);
                let last = self.shown.len().saturating_sub(1);
                if i.menu { self.view = View::Settings(Settings { lines: SETTINGS + 1, ..Settings::new() }); return Order::Nothing; }
                if i.back { if self.search.is_empty() { return Order::Quit; } self.search.clear(); self.filter(); }
                if i.erase { self.search.pop(); self.filter(); }
                if !i.text.is_empty() { self.search += &i.text; self.at = 0; self.filter(); }
                if i.page_down { self.tab = (self.tab + 1) % TABS; } else if i.page_up { self.tab = (self.tab + TABS - 1) % TABS; }
                if self.tab != tab { (self.at, self.slide, self.open) = (0, 0.0, 0); self.filter(); return Order::Nothing; }
                self.at = walk(self.at, last + 1, COLUMNS, i);
                if self.at != at { self.still = 0; }
                if i.ok && !self.shown.is_empty() { self.status.clear(); self.view = View::Actions(0); }
            }
        }
        Order::Nothing
    }

    /// `preview`: the selected game being played, or why it cannot be. `art`: covers and pictures of the mods, by name.
    pub fn draw(&mut self, s: &mut Screen, preview: Result<&Source, &str>, art: &Pictures) {
        let w = W as i32;
        let picture = |name: &str| art.get(name).and_then(|p| p.as_ref());
        let kind = self.selected().map_or(0, |g| g.entry.kind);
        let color = CONSOLE[kind as usize];
        // The room takes the colours of the game.
        let cover = self.selected().and_then(|g| picture(&self.cover(g)));
        for (m, to) in self.mood.iter_mut().flatten().zip(mood(cover, color).iter().flatten()) { *m += (to - *m) * 0.08; }
        wash(s, &self.mood, 0, PH);
        // The selected one last: it covers its neighbours.
        let from = self.slide.floor() as usize * COLUMNS;
        let near = |k: &usize| *k != self.at;
        for k in (from..(from + 4 * COLUMNS).min(self.shown.len())).filter(near).chain((!self.shown.is_empty()).then_some(self.at)) {
            let g = &self.games[self.shown[k]];
            let on = k == self.at;
            let (cx, cy) = ((8 + (k % COLUMNS) as i32 * 99 + 48) * D, 60 * D + (((k / COLUMNS) as f32 - self.slide) * 89.0 * D as f32) as i32 + 43 * D);
            let grow = if on { 1.0 + 0.13 * slow(self.still, 12) } else { 1.0 } * if matches!(self.view, View::List) { pop(self.open, k.saturating_sub(from)) } else { 1.0 };
            let (tw, th) = ((92.0 * D as f32 * grow) as i32, (82.0 * D as f32 * grow) as i32);
            if th < 24 { continue; }
            let place = [cx - tw / 2, cy - th / 2, tw, th];
            // Its edge breathes.
            let edge = on.then(|| blend(color, WHITE, (64.0 + 64.0 * (self.tick as f32 * 0.08).sin()) as u32));
            match picture(&self.cover(g)) {
                Some(p) => { framed(s, place, p, edge); }
                None => {
                    if let Some(c) = edge { let h = if g.entry.kind == 2 { th * 7 / 10 } else { th }; let cw = if g.entry.kind == 2 { tw } else { tw * 9 / 10 }; curved(s, [cx - cw / 2 - 4, cy - h / 2 - 4, cw + 8, h + 8], 13, c); }
                    cartridge(s, place, g.entry.kind as usize, &g.entry.name);
                }
            }
            if self.cfg.favorites.contains(&g.entry.id()) { curved(s, [cx + tw / 2 - 26, cy - th / 2 - 2, 26, 26], 13, BLACK); letter(s, PW, cx + tw / 2 - 21, cy - th / 2 + 3, STAR, GOLD, 2); }
        }
        if self.shown.is_empty() { middle(s, 155, 180, tr("AUCUN JEU ICI", "NO GAMES HERE"), PALE); }
        // Where the list is.
        let lines = self.shown.len().div_ceil(COLUMNS);
        if lines > 3 { let h = (270 * 3 / lines as i32).max(10); round(s, 306, 60, 3, 270, 1, BLACK); round(s, 306, 60 + ((270 - h) as f32 * self.slide / (lines - 3) as f32) as i32, 3, h, 1, color); }
        // Covers go under both ends of the screen.
        wash(s, &self.mood, 0, 56 * DOTS);
        shade(s, [0, 0, PW as i32, 30 * D], 150);
        rect(s, 0, 30, w, 1, color);
        for (k, c) in "GB RECOMP".chars().enumerate() { glyph(s, 12 + k as i32 * 17, 8, c as u8, if k < 2 { color } else { WHITE }, 2); }
        let count = trf!("{} JEUX", "{} GAMES", self.shown.len());
        text(s, w - 12 - count.len() as i32 * 8, 12, &count, PALE);
        let mut x = 8;
        for (k, (t, c)) in tabs().iter().enumerate() {
            let width = t.len() as i32 * 8 + 10;
            if k == self.tab { round(s, x, 37, width, 14, 7, *c); }
            text(s, x + 5, 40, t, if k == self.tab { BLACK } else { PALE });
            x += width + 3;
        }
        let (px, py, pw, ph) = handheld(s, kind, preview.is_ok());
        match preview {
            Ok(p) => crate::ui::picture(s, p, (px, py, pw, ph), false),
            Err(why) => {
                rect(s, px as i32, py as i32, pw as i32, ph as i32, if kind == 0 { 0x8B956D } else { BLACK });
                for (k, l) in why.lines().enumerate() { middle(s, (px + pw / 2) as i32, (py + ph / 2) as i32 - 4 + k as i32 * 12, l, if kind == 0 { 0x1F1F1F } else { GREY }); }
            }
        }
        wash(s, &self.mood, 332 * DOTS, PH);
        if let Some(g) = self.selected() {
            text(s, 316, 322, &fitted(&g.entry.name, 32, Some(self.still)), WHITE);
            let label = KINDS[kind as usize];
            round(s, 632 - label.len() as i32 * 8 - 8, 319, label.len() as i32 * 8 + 8, 14, 7, color);
            text(s, 628 - label.len() as i32 * 8, 322, label, BLACK);
        }
        shade(s, [0, 338 * D, PW as i32, 22 * D], 150);
        let find = trf!("CHERCHER: {}{}", "SEARCH: {}{}", fitted(&self.search, 40, None), if self.tick / 20 % 2 == 0 { "_" } else { " " });
        let help = match self.view { View::Settings(Settings { page: Page::Settings, .. }) => tr("TAB:CHANGER DE DOSSIER  ECHAP:RETOUR", "TAB:CHANGE FOLDER  ESC:BACK"), View::Mods { .. } | View::Disk { .. } => tr("ENTREE:CHOISIR  ECHAP:RETOUR", "ENTER:CHOOSE  ESC:BACK"), _ if !self.search.is_empty() => &find, _ => tr("ENTREE:JOUER  PAGE HAUT/BAS:ONGLETS  TAB:REGLAGES  LETTRES:CHERCHER", "ENTER:PLAY  PAGE UP/DOWN:TABS  TAB:SETTINGS  LETTERS:SEARCH") };
        let said = fitted(&self.status, 76, Some(self.tick));
        let help = if self.status.is_empty() { help } else { &said };
        if self.status.is_empty() { text(s, 12, 346, help, if self.search.is_empty() { PALE } else { WHITE }); } else { text(s, 12, 346, help, GOLD); }
        if !matches!(self.view, View::List) { shade(s, [0, 31 * D, PW as i32, 307 * D], 130); }
        match &self.view {
            View::List => {}
            View::Settings(p) => p.draw(s, &self.cfg, self.tick),
            View::Actions(k) => {
                let Some(g) = self.selected() else { return };
                let list = self.actions(g);
                let up = (1.0 - slow(self.still, 10)) * 16.0;
                let y = 92 + up as i32;
                panel(s, 110, y, 420, 170, color);
                match cover { Some(p) => framed(s, [124, y + 14, 140, 142].map(|v| v * D), p, None), None => cartridge(s, [130, y + 20, 128, 130].map(|v| v * D), kind as usize, &g.entry.name) }
                for (k, l) in wrapped(&g.entry.name, 29).iter().take(3).enumerate() { text(s, 280, y + 16 + k as i32 * 12, l, WHITE); }
                for (n, (_, l)) in list.iter().enumerate() {
                    let (by, on) = (y + 60 + n as i32 * 25, n == *k);
                    round(s, 280, by, 236, 21, 6, if on { color } else { EDGE });
                    text(s, 290, by + 7, l, if on { BLACK } else { WHITE });
                }
            }
            View::Mods { page, at, .. } if grid(page) => {
                shade(s, [0, 31 * D, PW as i32, 307 * D], 150);
                let n = page.list.len();
                let from = self.turn.floor() as usize * MODS;
                for k in (from..(from + 4 * MODS).min(n)).filter(|k| k != at).chain([*at]) {
                    let (i, on) = (&page.list[k], k == *at);
                    let grow = if on { slow(self.still, 10) * 8.0 } else { 0.0 } as i32;
                    let (x, y) = ((14 + (k % MODS) as i32 * 124) * D, 56 * D + (((k / MODS) as f32 - self.turn) * 92.0 * D as f32) as i32);
                    let (pw, ph) = { let p = pop(self.open, k.saturating_sub(from)); (((116 * D + 2 * grow) as f32 * p) as i32, ((74 * D + 2 * grow) as f32 * p) as i32) };
                    if ph < 24 { continue; }
                    let place = [x + 58 * D - pw / 2, y + 37 * D - ph / 2, pw, ph];
                    match picture(&i.about.picture) { Some(p) => framed(s, place, p, on.then_some(GOLD)), None => { if on { curved(s, [place[0] - 4, place[1] - 4, place[2] + 8, place[3] + 8], 12, GOLD); } curved(s, place, 8, PANEL); } }
                    let name = fitted(&i.name, 14, on.then_some(self.still));
                    let (tx, ty) = (x / D + 58 - name.chars().count() as i32 * 4, y / D + 79);
                    text(s, tx, ty, &name, if on { WHITE } else { PALE });
                }
                // Under both ends too.
                rect(s, 0, 31, w, 18, BLACK);
                text(s, 12, 36, &page.title, GOLD);
                let count = trf!("{} SUR {n}", "{} OF {n}", at + 1);
                text(s, w - 12 - count.len() as i32 * 8, 36, &count, PALE);
                rect(s, 0, 328, w, 32, BLACK);
                middle(s, 320, 332, &fitted(&page.list[*at].name, 76, Some(self.still)), WHITE);
                text(s, 12, 346, help, if self.status.is_empty() { GREY } else { GOLD });
            }
            View::Mods { page, picture: of, .. } if page.list.is_empty() => {
                menu(s, &page.title, &[(trf!("UN INSTANT{}", "ONE MOMENT{}", ".".repeat(self.tick as usize / 16 % 4)), String::new())], 0, self.tick);
                if let Some(p) = picture(of).or(cover) { framed(s, [16, 110, 124, 140].map(|v| v * D), p, Some(color)); }
            }
            // The list below the picture, and the words beside.
            View::Mods { page, at, picture: of, .. } => {
                shade(s, [0, 31 * D, PW as i32, 307 * D], 170);
                let i = &page.list[*at];
                let delete = matches!(i.pick, Pick::Delete(_));
                rect(s, 0, 31, w, 18, BLACK);
                text(s, 12, 36, &fitted(&page.title, 64, Some(self.tick)), GOLD);
                let up = ((1.0 - slow(self.still, 10)) * 10.0 * D as f32) as i32;
                let place = [14 * D, 58 * D + up, 272 * D, 160 * D];
                // The small one of the gallery until the large one comes.
                match picture(&i.about.picture).or(picture(of)).or(if delete { None } else { cover }) { Some(p) => framed(s, place, p, Some(color)), None => {
                    // The cartridge of the game it is about.
                    let (k, name) = i.about.picture.split_once('/').and_then(|(k, n)| Some((k.parse().ok().filter(|&k: &usize| k < 3)?, n))).unwrap_or((kind as usize, self.selected().map_or("", |g| &g.entry.name)));
                    cartridge(s, [70 * D, place[1], 160 * D, place[3]], k, name);
                } }
                let from = at.saturating_sub(2).min(page.list.len().saturating_sub(5));
                for (n, l) in page.list.iter().enumerate().skip(from).take(5) {
                    let (y, on) = (228 + (n - from) as i32 * 21, n == *at);
                    let sure = on && self.sure;
                    round(s, 14, y, 272, 18, 5, if sure { RED } else if on { color } else { EDGE });
                    let t = if sure { tr("SUPPRIMER ? ENTREE POUR OUI", "DELETE? ENTER FOR YES").into() } else { fitted(&l.name, 32, on.then_some(self.still)) };
                    text(s, 22, y + 5, &t, if sure || !on { WHITE } else { BLACK });
                }
                panel(s, 298, 56, 334, 276, EDGE);
                let all = told(if i.about.text.is_empty() { tr("PATCH SANS DESCRIPTION.", "PATCH WITHOUT DESCRIPTION.") } else { &i.about.text });
                for (k, l) in all.iter().skip(self.read).take(READ).enumerate() { text(s, 307, 66 + k as i32 * 12, l, if self.read + k == 0 { WHITE } else { PALE }); }
                let long = all.len().saturating_sub(READ);
                if long > 0 { let h = (252 * READ / all.len()) as i32; round(s, 627, 66, 3, 252, 1, BLACK); round(s, 627, 66 + (252 - h) * self.read as i32 / long as i32, 3, h, 1, color); }
                rect(s, 0, 338, w, 22, BLACK);
                let does = match i.pick { Pick::Play(_) => tr("JOUER", "PLAY"), Pick::Ask(Ask::Install(..)) => tr("TELECHARGER", "DOWNLOAD"), Pick::Delete(_) => tr("SUPPRIMER", "DELETE"), Pick::Back => tr("RETOUR", "BACKSPACE"), _ => tr("OUVRIR", "OPEN") };
                let keys = trf!("ENTREE:{does}{}  ECHAP:RETOUR", "ENTER:{does}{}  ESC:BACK", if long > 0 { tr("  PAGE HAUT/BAS:LIRE LA SUITE", "  PAGE UP/DOWN:READ ON") } else { "" });
                text(s, 12, 346, if self.status.is_empty() { &keys } else { help }, if self.status.is_empty() { PALE } else { GOLD });
            }
            View::Disk { at, room } => {
                const HUES: [u32; 4] = [0x35B8C8, GOLD, 0xE0488C, 0x4FB860];
                panel(s, 90, 44, 460, 284, GREY);
                middle(s, 320, 56, tr("ESPACE DISQUE", "DISK SPACE"), GOLD);
                let all: u64 = room.iter().map(|r| r.1).sum();
                text(s, 106, 74, &trf!("{} UTILISES", "{} USED", weight(all)), WHITE);
                let left = trf!("{} LIBRES", "{} FREE", weight(self.free));
                text(s, 534 - left.len() as i32 * 8, 74, &left, PALE);
                round(s, 106, 88, 428, 14, 5, EDGE);
                let (mut x, grow) = (108.0, slow(self.open, 40));
                for (r, c) in room.iter().zip(HUES) { if r.1 > 0 { let n = (424.0 * r.1 as f32 / all as f32).max(2.0) * grow; rect(s, x as i32, 90, (n as i32).max(1).min(532 - x as i32), 10, c); x += n; } }
                let files = |k: usize, one: &str| format!("{} {one}{}", room[k].0, if room[k].0 > 1 { "S" } else { "" });
                let kept = limit(self.cfg.room);
                let list = [(tr("IMAGES", "PICTURES"), files(0, tr("IMAGE", "PICTURE")), weight(room[0].1), Some(HUES[0])), (tr("LIMITE DES IMAGES", "LIMIT OF THE PICTURES"), tr("LES PLUS ANCIENNES PARTENT D'ABORD", "THE OLDEST GO FIRST").into(), format!("< {kept} >"), None),
                    ("MODS", files(1, "MOD"), weight(room[1].1), Some(HUES[1])), (tr("ETATS SAUVES", "SAVED STATES"), files(2, tr("ETAT", "STATE")), weight(room[2].1), Some(HUES[2])), (tr("SAUVEGARDES DES JEUX", "SAVES OF THE GAMES"), tr("JAMAIS EFFACEES PAR LE PROGRAMME", "NEVER DELETED BY THE PROGRAM").into(), weight(room[3].1), Some(HUES[3]))];
                for (k, (name, more, value, hue)) in list.iter().enumerate() {
                    let (y, on) = (112 + k as i32 * 42, k == *at);
                    let sure = on && self.sure;
                    round(s, 102, y, 436, 36, 6, if sure { RED } else if on { EDGE } else { PANEL });
                    if let Some(c) = hue { round(s, 112, y + 10, 16, 16, 4, *c); }
                    text(s, 140, y + 8, name, WHITE);
                    let what = match k { _ if sure => tr("ENTREE POUR TOUT EFFACER, ELLES REVIENDRONT", "ENTER TO CLEAR ALL, THEY WILL COME BACK"), 0 if on && room[0].0 > 0 => tr("ENTREE: TOUT EFFACER", "ENTER: CLEAR ALL"), 2 | 3 if on => tr("ENTREE: CHOISIR QUOI SUPPRIMER", "ENTER: CHOOSE WHAT TO DELETE"), _ => more };
                    text(s, 140, y + 21, what, if on { WHITE } else { GREY });
                    text(s, 528 - value.len() as i32 * 8, y + 8, value, if on { GOLD } else { PALE });
                }
            }
            View::Folder { path, list, at } => {
                let from = at.saturating_sub(6).min(list.len().saturating_sub(14));
                let lines: Vec<_> = list.iter().skip(from).take(14).map(|l| (fitted(l, 36, None), String::new())).collect();
                let title = if path.as_os_str().is_empty() { tr("OU SONT VOS JEUX ?", "WHERE ARE YOUR GAMES?").into() } else { path.to_string_lossy() };
                menu(s, &title, &lines, at - from, self.tick);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn blank() -> Box<Screen> { vec![0; PW * PH].into_boxed_slice().try_into().unwrap() }
    fn press(l: &mut Launcher, f: impl Fn(&mut Input)) -> Order { let mut i = Input::default(); f(&mut i); l.update(&i) }
    fn entry(n: &str, kind: u8) -> Entry { Entry { name: n.into(), kind, place: crate::zip::Place::File(n.into()), patch: None } }
    fn launcher() -> Launcher {
        let g = |n: &str, k: u8| Game { entry: entry(n, k), state: false };
        Launcher::new(Config::default(), vec![g("Kirby", 0), g("Metroid Fusion", 2), g("Metroid II", 0), g("Zelda", 1)])
    }
    fn book() -> Book {
        let t = |n: u32, got| crate::ra::Trophy { id: n, title: format!("Succès {n}"), text: "Une description plutôt longue, qui dépasse la largeur prévue".into(), points: 5, badge: "1".into(), got, trigger: None };
        Book { game: 1, title: "Jeu".into(), icon: "Images/1".into(), list: (0..30).map(|n| t(n, n % 3 == 0)).collect() }
    }

    #[test]
    fn search_then_play() {
        let mut l = launcher();
        press(&mut l, |i| i.text = "oid met".into());
        assert_eq!(l.shown, [1, 2]);
        press(&mut l, |i| i.right = true);
        press(&mut l, |i| i.ok = true);
        assert_eq!(press(&mut l, |i| i.ok = true), Order::Play(entry("Metroid II", 0), false));
        assert_eq!(l.cfg.recents, ["Metroid II.gb"]);
        // A saved state adds a line below.
        l.selected_mut().unwrap().state = true;
        press(&mut l, |i| i.ok = true); press(&mut l, |i| i.down = true);
        assert_eq!(press(&mut l, |i| i.ok = true), Order::Play(entry("Metroid II", 0), true));
        // Escape clears the search before leaving.
        assert_eq!(press(&mut l, |i| i.back = true), Order::Nothing);
        assert_eq!((l.shown.len(), press(&mut l, |i| i.back = true)), (4, Order::Quit));
    }

    #[test]
    fn tabs_and_favorites() {
        let mut l = launcher();
        press(&mut l, |i| i.ok = true); press(&mut l, |i| i.down = true); press(&mut l, |i| i.ok = true);
        assert_eq!(l.cfg.favorites, ["Kirby.gb"]);
        for shown in [&[0, 2][..], &[3], &[1], &[0], &[]] { press(&mut l, |i| i.page_down = true); assert_eq!(l.shown, shown); }
    }

    #[test]
    fn a_mod_is_found_then_played() {
        let mut l = launcher();
        let open = |l: &mut Launcher| { press(l, |i| i.ok = true); press(l, |i| i.up = true); press(l, |i| i.ok = true); };
        open(&mut l);
        assert_eq!(press(&mut l, |i| i.ok = true), Order::Ask(entry("Kirby", 0), Ask::Mods));
        // Nothing to choose until the answer comes.
        assert_eq!(press(&mut l, |i| i.ok = true), Order::Nothing);
        l.found(Ok(Mods { title: "t".into(), list: ["Autre.ips", "Kirby - Bleu.ips"].map(|p| mods::Item { name: p.into(), pick: Pick::Play(p.into()), about: Default::default() }).into() }));
        press(&mut l, |i| i.down = true);
        let Order::Play(e, false) = press(&mut l, |i| i.ok = true) else { panic!() };
        assert_eq!((e.id().as_str(), &l.cfg.recents[..]), ("Kirby + Kirby - Bleu.gb", &["Kirby.gb".to_string()][..]));
        // An answer that comes too late, then a refusal.
        l.found(Err("tard".into()));
        assert!(l.status.is_empty());
        open(&mut l); press(&mut l, |i| i.ok = true); l.found(Err("non".into()));
        assert_eq!(l.status, "non");
        // Back to the mods at hand, to the list, then out.
        assert_eq!([0; 2].map(|_| press(&mut l, |i| i.back = true)), [Order::Nothing, Order::Quit]);
    }

    #[test]
    fn deleting_is_asked_twice() {
        let mut l = launcher();
        let item = |n: &str| mods::Item { name: n.into(), pick: Pick::Delete(vec![]), about: Default::default() };
        l.enter(Mods { title: "t".into(), list: vec![item("a"), item("b")] }, String::new());
        let left = |l: &Launcher| match &l.view { View::Mods { page, .. } => page.list.len(), _ => 0 };
        press(&mut l, |i| i.ok = true); press(&mut l, |i| i.down = true); press(&mut l, |i| i.ok = true);
        assert_eq!(left(&l), 2);
        press(&mut l, |i| i.ok = true); assert_eq!(left(&l), 1);
        press(&mut l, |i| i.ok = true); assert_eq!(left(&l), 1);
        press(&mut l, |i| i.ok = true); assert_eq!(left(&l), 0);
        l.view = View::Disk { at: 0, room: [(1, 1); 4] };
        assert_eq!([0; 2].map(|_| press(&mut l, |i| i.ok = true)), [Order::Nothing, Order::Tidy(0)]);
        assert_eq!(press(&mut l, |i| i.back = true), Order::Tidy(250_000_000));
    }

    #[test]
    fn settings_survive_a_restart() {
        let mut c = Config { dir: "C:\\Jeux = GB".into(), ..Config::default() };
        let mut p = Pause::new(false, Default::default(), 0, vec![], false);
        let b = Book::default();
        let mut press = |c: &mut Config, f: fn(&mut Input)| { let mut i = Input::default(); f(&mut i); p.update(&i, c, &b) };
        for _ in 0..3 { press(&mut c, |i| i.up = true); } press(&mut c, |i| i.ok = true); // settings
        press(&mut c, |i| i.ok = true); // full screen
        press(&mut c, |i| i.down = true); press(&mut c, |i| i.left = true); // volume
        for _ in 0..4 { press(&mut c, |i| i.up = true); } press(&mut c, |i| i.ok = true); // keys
        press(&mut c, |i| i.ok = true); press(&mut c, |i| i.key = Some(0x51)); // A = Q
        press(&mut c, |i| i.back = true);
        assert!(c.full && c.volume == 9 && c.keys[0] == 0x51 && c.keys[1..] == [0; 9]);
        // Connecting: the password goes to the server only.
        press(&mut c, |i| i.down = true); press(&mut c, |i| i.ok = true);
        press(&mut c, |i| i.text = "Moi".into()); press(&mut c, |i| i.ok = true); press(&mut c, |i| i.text = "secret".into()); press(&mut c, |i| i.ok = true); press(&mut c, |i| i.ok = true);
        assert!(c.ask == Some(("Moi".into(), "secret".into())) && !c.write().contains("secret"));
        press(&mut c, |i| i.back = true); press(&mut c, |i| i.back = true);
        assert_eq!(press(&mut c, |i| i.back = true), Choice::Resume);
        (c.ask, c.said) = (None, String::new());
        (c.user, c.token) = ("Moi".into(), "abc".into());
        c.waiting.push(Waiting { user: "Moi".into(), id: 5, hash: "ff".into(), when: 9 });
        assert!(Config::read(&c.write()) == c);
    }

    #[test]
    fn a_state_goes_to_its_place() {
        let slot = || Some(Slot { shot: vec![0x123456; 160 * 144], wide: 160, age: 90 });
        let mut c = Config::default();
        let mut p = Pause::new(false, [slot(), None, slot(), None, None, None], 0, vec![], false);
        let mut s = blank();
        let b = book();
        let mut press = |f: fn(&mut Input)| { let mut i = Input::default(); f(&mut i); let r = p.update(&i, &mut c, &b); p.draw(&mut s, &c, "JEU", (160, 144), (&b, &Pictures::new()), 0); r };
        press(|i| i.down = true); press(|i| i.down = true); press(|i| i.ok = true);
        for _ in 0..40 { press(|_| {}); }
        // Nothing to load in the second place.
        press(|i| i.right = true);
        assert_eq!(press(|i| i.ok = true), Choice::Stay);
        press(|i| i.right = true);
        assert_eq!(press(|i| i.ok = true), Choice::Load(2));
        for _ in 0..40 { press(|_| {}); }
        press(|i| i.back = true); press(|i| i.up = true); press(|i| i.ok = true);
        press(|i| i.right = true);
        assert_eq!(press(|i| i.ok = true), Choice::Save(1));
        press(|i| i.back = true); press(|i| i.down = true); press(|i| i.down = true); press(|i| i.ok = true);
        for _ in 0..40 { press(|i| i.down = true); }
        // From the last line: its badges and those of the two lines above, after the picture of the game.
        assert_eq!(p.wanted(&b).len(), 1 + 30 - 2 * 7);
        assert!(s.contains(&GOLD));
    }

    #[test]
    fn effects_end_on_the_game() {
        // Small, usual and large windows, then one resized in the middle.
        for (w, h) in [(1, 1), (160, 144), (1080, 720), (2160, 1440)] {
            let (old, new) = (vec![0x202020; w * h], (0..(w * h) as u32).collect::<Vec<_>>());
            let mut e = Effect::loaded(1, (old.clone(), w), (new.clone(), w));
            let mut last = vec![];
            while e.holds() { last = old.clone(); assert!(e.draw(&mut last, w)); }
            // Nearly full when the game goes on, and no trace once it is over.
            assert!(last.iter().zip(&new).filter(|(a, b)| a == b).count() * 10 >= w * h * 8 || w < 200, "{w}");
            let mut n = 0;
            while e.draw(&mut vec![0; 64 * 48], 64) { n += 1; assert!(n < 200); }
            let mut e = Effect::saved(0, (new, w));
            assert!(!e.holds());
            while e.draw(&mut last, w) {}
            let mut t = Toast::new("Bravo".into(), "Un succès".into(), String::new());
            let mut n = 0;
            while t.draw(&mut old.clone(), w, &Pictures::new()) { n += 1; assert!(n < 400); }
        }
        let c = chime(true, 48000);
        assert!(c.len() == 9600 && c.iter().any(|s| s[0] > 2000) && c[9599][0].abs() < 700);
    }

    #[test]
    fn every_screen_can_be_drawn() {
        let mut s = blank();
        let mut l = launcher();
        // Very narrow and very flat ones too.
        let art: Pictures = [("/a", 1), ("0/Metroid II", 300), ("1/Zelda", 20)].into_iter().map(|(n, w)| (n.to_string(), Some((w, vec![0xABCDEF; 300])))).collect();
        assert_eq!([0, 4, 6, 8, 299].map(|at| first(at, 300, 3)), [0, 0, 1, 1, 97]);
        l.games[0].entry.name = "Une très longue ligne ~ qui dépasse largement la place prévue [!] 日本".into();
        assert_eq!([(0, 0), (6, 3), (99, 0)].map(|(o, k)| (pop(o, k) * 100.0).round()), [0.0, 0.0, 100.0]);
        assert!((0..60).any(|o| pop(o, 0) > 1.05));
        let mut windows = 0;
        for k in 0..600 {
            let i = Input { ok: k % 7 == 0, down: k % 3 == 0, menu: k % 41 == 0, back: k % 23 == 0, right: k % 11 == 0, ..Default::default() };
            l.update(&i);
            if k == 300 { l.view = View::Mods { page: Mods { title: "t".into(), list: (0..40).map(|_| mods::Item { name: "Mod".into(), pick: Pick::Ask(Ask::Files(1, String::new())), about: mods::About { picture: "/a".into(), text: "Un texte <b>\n\n".repeat(30) } }).collect() }, at: 0, picture: String::new(), back: None }; }
            if k == 400 { l.view = View::Disk { at: 0, room: [(1, 1), (0, 0), (3, 1 << 40), (9, 9)] }; }
            if k == 450 { l.view = View::Mods { page: Mods { title: "t".into(), list: vec![mods::Item { name: "m".into(), pick: Pick::Delete(vec![]), about: mods::About { picture: "/a".into(), text: "mot ".repeat(900) } }; 9] }, at: 0, picture: String::new(), back: None }; }
            l.draw(&mut s, Err("PAS\nD'APERCU"), &art);
            windows += (s.contains(&WHITE) && s.contains(&PANEL)) as u32;
        }
        assert!(windows > 100, "{windows}");
    }
}
