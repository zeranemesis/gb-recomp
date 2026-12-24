//! Covers of the games, badges of the achievements, pictures of the mods: fetched away from the window, and kept small.
use crate::{image, mods::code, net::ask, ra::Json, ui::Pictures, zip::KINDS};
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::{mpsc::{channel, Receiver}, Arc, Condvar, Mutex}, time::Duration};

/// Covers of the libretro project, named like the games.
const SHELF: [&str; 3] = ["Nintendo_-_Game_Boy", "Nintendo_-_Game_Boy_Color", "Nintendo_-_Game_Boy_Advance"];
/// Dots of the longest side: covers, then pictures of the mods, which are not kept.
const MOST: usize = 224;
const LARGE: usize = 540;

/// "Zelda II (USA) (Rev 1)": what games are compared by, then what is between brackets.
pub fn title(name: &str) -> String { name[..name.find(" (").or(name.find(" [")).unwrap_or(name.len())].chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect() }
pub fn tags(name: &str) -> HashSet<&str> { name.split_once('(').map_or(Default::default(), |t| t.1.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).collect()) }
/// The cover of a game, or of the same one sold elsewhere.
fn best<'a>(shelf: &'a HashMap<String, Vec<String>>, game: &str) -> Option<&'a str> {
    let mine = tags(game);
    shelf.get(&title(game))?.iter().max_by_key(|n| { let t = tags(n); (n.as_str() == game, t.intersection(&mine).count(), usize::MAX - t.len()) }).map(String::as_str)
}
/// Each dot is the mean of those it stands for.
pub fn shrink((w, d): (usize, Vec<u32>), most: usize) -> (usize, Vec<u32>) {
    let h = d.len() / w;
    let long = w.max(h);
    if long <= most { return (w, d); }
    let (nw, nh) = ((w * most / long).max(1), (h * most / long).max(1));
    let mut out = Vec::with_capacity(nw * nh);
    for y in 0..nh { for x in 0..nw {
        let (mut sum, mut n) = ([0u32; 3], 0);
        for row in d.chunks_exact(w).take((y + 1) * h / nh).skip(y * h / nh) { for c in &row[x * w / nw..(x + 1) * w / nw] { for k in 0..3 { sum[k] += c >> (k * 8) & 255; } n += 1; } }
        out.push((0..3).fold(0, |v, k| v | sum[k] / n << (k * 8)));
    } }
    (nw, out)
}
/// Two bytes for the width, then three for each dot.
fn packed((w, d): &(usize, Vec<u32>)) -> Vec<u8> { (*w as u16).to_le_bytes().into_iter().chain(d.iter().flat_map(|c| { let b = c.to_le_bytes(); [b[0], b[1], b[2]] })).collect() }
fn unpacked(d: &[u8]) -> Option<(usize, Vec<u32>)> {
    let (w, d) = d.split_first_chunk()?;
    let w = u16::from_le_bytes(*w) as usize;
    (w > 0 && !d.is_empty() && d.len() % (w * 3) == 0).then(|| (w, d.chunks_exact(3).map(|c| u32::from_le_bytes([c[0], c[1], c[2], 0])).collect()))
}

type Shelf = Mutex<Option<HashMap<String, Vec<String>>>>;
/// Names of the covers of a console: asked once a month.
fn shelf(dir: &Path, kind: usize) -> HashMap<String, Vec<String>> {
    let kept = dir.join(format!("{}.txt", KINDS[kind]));
    let old = fs::metadata(&kept).and_then(|m| m.modified()).map_or(true, |t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(30 * 86400)));
    let fresh = || {
        let j = Json::read(&String::from_utf8_lossy(&ask("api.github.com", &format!("/repos/libretro-thumbnails/{}/git/trees/master:Named_Boxarts", SHELF[kind]), None)?))?;
        let l: Vec<&str> = j.at("tree").list().iter().filter_map(|f| f.at("path").text().strip_suffix(".png")).collect();
        (!l.is_empty()).then(|| l.join("\n"))
    };
    let new = if old { fresh() } else { None };
    if let Some(t) = &new { let _ = fs::write(&kept, t); }
    let mut all: HashMap<String, Vec<String>> = HashMap::new();
    for n in new.or_else(|| fs::read_to_string(&kept).ok()).unwrap_or_default().lines() { all.entry(title(n)).or_default().push(n.into()); }
    all
}
/// `key`: `number of the console/name of the game`, `Badge/number` or `Images/number` at RetroAchievements, or `/path` at GameBanana.
fn fetch(dir: &Path, shelves: &[Shelf; 3], key: &str) -> Option<(usize, Vec<u32>)> {
    if key.starts_with('/') { return Some(shrink(image::read(&ask("images.gamebanana.com", key, None)?)?, LARGE)); }
    let (kind, game) = key.split_once('/')?;
    if matches!(kind, "Badge" | "Images") {
        // Given by the server, and made a name of file here.
        if game.is_empty() || !game.bytes().all(|b| b.is_ascii_alphanumeric()) { return None; }
        let kept = dir.join(kind).join(format!("{game}.img"));
        if let Some(p) = fs::read(&kept).ok().and_then(|d| unpacked(&d)) { return Some(p); }
        let p = shrink(image::read(&ask("media.retroachievements.org", &format!("/{key}.png"), None)?)?, MOST);
        let _ = fs::create_dir_all(dir.join(kind));
        let _ = fs::write(kept, packed(&p));
        return Some(p);
    }
    let kind = kind.parse().ok().filter(|&k: &usize| k < 3)?;
    let dir = dir.join(KINDS[kind]);
    let kept = dir.join(format!("{game}.img"));
    if let Some(p) = fs::read(&kept).ok().and_then(|d| unpacked(&d)) { return Some(p); }
    let _ = fs::create_dir_all(&dir);
    let name = { let mut s = shelves[kind].lock().ok()?; format!("{}.png", best(s.get_or_insert_with(|| shelf(dir.parent().unwrap_or(&dir), kind)), game)?) };
    let get = |n: &str| ask("raw.githubusercontent.com", &format!("/libretro-thumbnails/{}/master/Named_Boxarts/{}", SHELF[kind], code(n)), None);
    let mut d = get(&name)?;
    // Some only hold the name of another one.
    if d.len() < 300 { if let Some(n) = std::str::from_utf8(&d).ok().filter(|n| n.ends_with(".png")) { d = get(n)?; } }
    let p = shrink(image::read(&d)?, MOST);
    let _ = fs::write(kept, packed(&p));
    Some(p)
}

pub struct Art { jobs: Arc<(Mutex<Vec<String>>, Condvar)>, from: Receiver<(String, Option<(usize, Vec<u32>)>)>, pub map: Pictures }
impl Art {
    pub fn start(dir: PathBuf) -> Art {
        let ((to, from), jobs) = (channel(), Arc::new((Mutex::new(Vec::<String>::new()), Condvar::new())));
        let shelves: Arc<[Shelf; 3]> = Default::default();
        for _ in 0..3 {
            let (to, jobs, shelves, dir) = (to.clone(), jobs.clone(), shelves.clone(), dir.clone());
            std::thread::spawn(move || loop {
                // The last one asked is the one being looked at.
                let key = { let Ok(mut l) = jobs.1.wait_while(jobs.0.lock().unwrap(), |l| l.is_empty()) else { return }; l.pop().unwrap() };
                let p = fetch(&dir, &shelves, &key);
                if to.send((key, p)).is_err() { return; }
            });
        }
        Art { jobs, from, map: Pictures::new() }
    }
    /// Once for each picture shown: takes what came, asks what is missing.
    pub fn poll(&mut self, wanted: Vec<String>) {
        self.map.extend(self.from.try_iter());
        // shortcut: everything goes at once when there is too much, to be sorted by age if it is ever seen.
        if self.map.len() > 400 { self.map.clear(); }
        for key in wanted.into_iter().rev() {
            if self.map.contains_key(&key) { continue; }
            self.map.insert(key.clone(), None);
            if let Ok(mut l) = self.jobs.0.lock() { l.push(key); self.jobs.1.notify_one(); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn covers_are_found() {
        let mut s: HashMap<String, Vec<String>> = HashMap::new();
        for n in ["Zelda II (USA)", "Zelda II (Europe) (En,Fr)", "Zelda II (Japan)", "Mario _ Luigi (USA)"] { s.entry(title(n)).or_default().push(n.into()); }
        assert_eq!(best(&s, "Zelda II (USA) (Rev 1)"), Some("Zelda II (USA)"));
        assert_eq!(best(&s, "Zelda II (Europe) (Virtual Console)"), Some("Zelda II (Europe) (En,Fr)"));
        assert_eq!(best(&s, "Mario & Luigi (Europe)"), Some("Mario _ Luigi (USA)"));
        assert_eq!(best(&s, "Zelda (USA)"), None);
    }
    #[test]
    fn small_pictures() {
        assert_eq!(shrink((4, vec![0x100000, 0x300000, 2, 4, 0x100000, 0x300000, 2, 4]), 2), (2, vec![0x200000, 3]));
        let p = shrink((500, vec![0x123456; 500 * 300]), 100);
        assert!(p.0 == 100 && p.1 == vec![0x123456; 100 * 60]);
        assert_eq!(unpacked(&packed(&p)), Some(p));
        assert!(unpacked(&[]).is_none() && unpacked(&[0, 0, 1]).is_none() && unpacked(&[2, 0, 1, 2, 3]).is_none());
    }
}
