//! What the program keeps on the disk, all below one folder: how much it takes, and what can go.
use crate::{lang::{english, tr, trf}, mods::{self, About, Item, Page, Pick}, zip::KINDS};
use std::{fs, path::{Component, Path, PathBuf}, time::SystemTime};

/// Most that the pictures may take, in millions of bytes.
pub const LIMITS: [u64; 5] = [100, 250, 500, 1000, u64::MAX / 1_000_000];
pub fn limit(k: u8) -> &'static str { [tr("100 MO", "100 MB"), tr("250 MO", "250 MB"), tr("500 MO", "500 MB"), tr("1 GO", "1 GB"), tr("SANS LIMITE", "NO LIMIT")][k as usize] }

struct File { path: PathBuf, size: u64, when: SystemTime }
/// Files of a folder, and of those right below.
fn files(dir: &Path) -> Vec<File> {
    let look = |d: &Path| fs::read_dir(d).into_iter().flatten().flatten().filter_map(|f| Some((f.path(), f.metadata().ok()?))).collect::<Vec<_>>();
    let mut out = vec![];
    for (path, m) in look(dir).into_iter().flat_map(|(p, m)| if m.is_dir() { look(&p) } else { vec![(p, m)] }) {
        if m.is_file() { out.push(File { path, size: m.len(), when: m.modified().unwrap_or(SystemTime::UNIX_EPOCH) }); }
    }
    out
}
fn ends(p: &Path, kind: &str) -> bool { p.extension().is_some_and(|e| e == kind) }

/// Number and size of the pictures, mods, states and saved games.
pub type Room = [(usize, u64); 4];
pub fn room(home: &Path) -> Room {
    let sum = |l: &[&File]| (l.len(), l.iter().map(|f| f.size).sum());
    let (images, mods, saves) = (files(&home.join("images")), files(&home.join("mods")), files(&home.join("sauvegardes")));
    let (states, saves): (Vec<_>, Vec<_>) = saves.iter().partition(|f| ends(&f.path, "etat"));
    let (count, _) = sum(&mods.iter().filter(|f| mods::is_patch(&f.path.to_string_lossy())).collect::<Vec<_>>());
    [sum(&images.iter().collect::<Vec<_>>()), (count, mods.iter().map(|f| f.size).sum()), sum(&states), sum(&saves)]
}
pub fn weight(n: u64) -> String {
    let tenth = |unit: u64| { let v = n.div_ceil(unit / 10); format!("{}{}{}", v / 10, tr(",", "."), v % 10) };
    let o = if english() { 'B' } else { 'O' };
    if n < 1_000_000 { format!("{} K{o}", n.div_ceil(1000)) } else if n < 1_000_000_000 { format!("{} M{o}", tenth(1_000_000)) } else { format!("{} G{o}", tenth(1_000_000_000)) }
}

/// Only what the program made and can do without: never a saved game, never a file elsewhere.
fn may_go(home: &Path, p: &Path) -> bool {
    p.strip_prefix(home).is_ok_and(|r| {
        let inside = r.components().all(|c| matches!(c, Component::Normal(_)));
        let kinds: &[&str] = match r.components().next() { Some(Component::Normal(d)) if d == "images" => &["img"], Some(Component::Normal(d)) if d == "mods" => &["ips", "bps", "ups", "txt"], Some(Component::Normal(d)) if d == "sauvegardes" => &["etat"], _ => &[] };
        inside && kinds.iter().any(|k| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(k)))
    })
}
pub fn remove(home: &Path, list: &[PathBuf]) -> Result<(), String> {
    for p in list.iter().filter(|p| may_go(home, p)) {
        match fs::remove_file(p) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(trf!("SUPPRESSION IMPOSSIBLE: {e}", "CANNOT DELETE: {e}")), _ => {} }
        // The folder of a game goes with its last mod: this refuses if anything is left.
        if let Some(d) = p.parent().filter(|d| d.parent() == Some(&home.join("mods"))) { let _ = fs::remove_dir(d); }
    }
    Ok(())
}
/// The oldest ones, for what stays to be below `most`.
fn excess(mut l: Vec<File>, most: u64) -> Vec<PathBuf> {
    l.sort_by_key(|f| f.when);
    let mut sum: u64 = l.iter().map(|f| f.size).sum();
    l.into_iter().take_while(|f| { let over = sum > most; sum -= f.size; over }).map(|f| f.path).collect()
}
/// Pictures come back by themselves when they are needed.
// shortcut: the first fetched go first, even if seen every day; keep the last time seen if players notice.
pub fn tidy(home: &Path, most: u64) { let _ = remove(home, &excess(files(&home.join("images")).into_iter().filter(|f| ends(&f.path, "img")).collect(), most)); }

/// "Game (USA).gba": where its cover is looked for. A mod has the one of its game.
fn cover(id: &str) -> String {
    let Some((name, kind)) = id.rsplit_once('.') else { return String::new() };
    let name = name.split(" + ").next().unwrap_or(name);
    KINDS.iter().position(|k| k.eq_ignore_ascii_case(kind)).map_or(String::new(), |k| format!("{k}/{name}"))
}
fn name(p: &Path) -> String { p.file_name().unwrap_or_default().to_string_lossy().into_owned() }
/// The mods kept, of every game or of one: choosing one deletes it.
pub fn mods(home: &Path, only: Option<&str>) -> Page {
    let mut all = files(&home.join("mods"));
    all.sort_by(|a, b| a.path.cmp(&b.path));
    let list = all.iter().filter(|f| mods::is_patch(&f.path.to_string_lossy())).filter_map(|f| {
        let game = name(f.path.parent()?);
        if only.is_some_and(|o| o != game) { return None; }
        let note = f.path.with_extension("txt");
        let mut about = About::read(&note);
        if about.picture.is_empty() { about.picture = cover(&game); }
        about.text = trf!("POUR {game}\n\n{}", "FOR {game}\n\n{}", about.text);
        let size = f.size + fs::metadata(&note).map_or(0, |m| m.len());
        Some(Item { name: format!("{}  {}", weight(size), f.path.file_stem()?.to_string_lossy()), pick: Pick::Delete(vec![f.path.clone(), note]), about })
    }).collect();
    Page { title: tr("SUPPRIMER DES MODS", "DELETE MODS").into(), list }
}
/// The states kept, game by game, the largest first.
pub fn states(home: &Path) -> Page { Page { title: tr("SUPPRIMER DES ETATS SAUVES", "DELETE SAVED STATES").into(), list: by_game(files(&home.join("sauvegardes"))) } }
fn by_game(files: Vec<File>) -> Vec<Item> {
    let mut games: std::collections::BTreeMap<String, (u64, Vec<PathBuf>)> = Default::default();
    // "Game (USA).gba.3.etat"
    for f in files { if let Some((id, _)) = name(&f.path).strip_suffix(".etat").and_then(|n| n.rsplit_once('.')) { let g = games.entry(id.into()).or_default(); g.0 += f.size; g.1.push(f.path); } }
    let mut l: Vec<_> = games.into_iter().collect();
    l.sort_by_key(|g| std::cmp::Reverse(g.1.0));
    l.into_iter().map(|(id, (size, paths))| {
        let text = trf!("{id}\n\n{} ETAT{} SUR CE JEU.\n\nLA SAUVEGARDE DU JEU LUI-MEME RESTE.", "{id}\n\n{} STATE{} OF THIS GAME.\n\nTHE SAVE OF THE GAME ITSELF STAYS.", paths.len(), if paths.len() > 1 { "S" } else { "" });
        Item { name: format!("{}  {id}", weight(size)), pick: Pick::Delete(paths), about: About { picture: cover(&id), text } }
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn file(name: &str, size: u64, day: u64) -> File { File { path: name.into(), size, when: SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(day * 86400) } }

    #[test]
    fn only_what_can_come_back_goes() {
        let home = Path::new("chez");
        for (p, yes) in [("chez/images/GB/Kirby.img", true), ("chez/mods/Kirby.gb/Bleu.IPS", true), ("chez/sauvegardes/Kirby.gb.1.etat", true), ("chez/sauvegardes/Kirby.gb.sav", false), ("chez/reglages.txt", false),
            ("chez/images/GB.txt", false), ("chez/mods/../sauvegardes/a.txt", false), ("ailleurs/images/a.img", false), ("chez/images/Kirby.gb", false), ("chez", false)] { assert_eq!(may_go(home, Path::new(p)), yes, "{p}"); }
    }
    #[test]
    fn the_oldest_go_first() {
        let l = || vec![file("b", 40, 2), file("a", 40, 1), file("c", 40, 3)];
        assert_eq!(excess(l(), 120), Vec::<PathBuf>::new());
        assert_eq!(excess(l(), 100), [PathBuf::from("a")]);
        assert_eq!(excess(l(), 0).len(), 3);
        assert_eq!([0, 1, 999_999, 1_000_000, 250_040_000, 1_900_000_000].map(weight), ["0 KO", "1 KO", "1000 KO", "1,0 MO", "250,1 MO", "1,9 GO"]);
    }
    #[test]
    fn states_by_game() {
        let l = by_game(vec![file("s/Kirby (USA).gb.1.etat", 10, 0), file("s/Zelda + Bleu.gba.2.etat", 5000, 0), file("s/Kirby (USA).gb.2.etat", 10, 0), file("s/Kirby (USA).gb.sav", 9, 0)]);
        assert_eq!(l.iter().map(|i| (i.name.as_str(), i.about.picture.as_str())).collect::<Vec<_>>(), [("5 KO  Zelda + Bleu.gba", "2/Zelda"), ("1 KO  Kirby (USA).gb", "0/Kirby (USA)")]);
        assert_eq!(l[1].pick, Pick::Delete(vec!["s/Kirby (USA).gb.1.etat".into(), "s/Kirby (USA).gb.2.etat".into()]));
    }
}
