//! Mods: patches laid over a game in memory, never on its file. Beside the game, in the folder of the mods, or from GameBanana.
use crate::{disk::weight, lang::{tr, trf}, ra::Json, zip::{self, Entry}};
use std::{fs, path::{Path, PathBuf}};

// ---- Patches ----
const KINDS: [&str; 3] = ["ips", "bps", "ups"];
/// Larger than any game.
const MOST: u64 = 64 << 20;
pub fn is_patch(name: &str) -> bool { name.trim_end().rsplit_once('.').is_some_and(|e| KINDS.contains(&e.1.to_ascii_lowercase().as_str())) }

fn crc(d: &[u8]) -> u32 {
    const TABLE: [u32; 256] = { let mut t = [0; 256]; let mut i = 0; while i < 256 { let (mut v, mut k) = (i as u32, 0); while k < 8 { v = v >> 1 ^ if v & 1 != 0 { 0xEDB8_8320 } else { 0 }; k += 1; } t[i] = v; i += 1; } t };
    !d.iter().fold(!0, |c, &b| c >> 8 ^ TABLE[(c as u8 ^ b) as usize])
}

/// The game once changed by a patch.
pub fn apply(rom: &[u8], patch: &[u8]) -> Result<Vec<u8>, String> {
    if let Some(p) = patch.strip_prefix(b"PATCH") { return ips(rom, p).ok_or(tr("PATCH ILLISIBLE", "PATCH CANNOT BE READ").into()); }
    let beat = patch.starts_with(b"BPS1");
    if !beat && !patch.starts_with(b"UPS1") || patch.len() < 16 { return Err(tr("PATCH ILLISIBLE", "PATCH CANNOT BE READ").into()); }
    // Both end with the sums of the game before, the game after, and the patch itself.
    let end = patch.len() - 12;
    let sum = |k: usize| patch[end + k * 4..].iter().take(4).rev().fold(0, |v, &b| v << 8 | b as u32);
    if sum(2) != crc(&patch[..end + 8]) { return Err(tr("PATCH ILLISIBLE", "PATCH CANNOT BE READ").into()); }
    if sum(0) != crc(rom) { return Err(tr("CE PATCH EST POUR UNE AUTRE VERSION DU JEU", "THIS PATCH IS FOR ANOTHER VERSION OF THE GAME").into()); }
    let p = &patch[4..end];
    if beat { bps(rom, p) } else { ups(rom, p) }.filter(|o| crc(o) == sum(1)).ok_or(tr("PATCH ILLISIBLE", "PATCH CANNOT BE READ").into())
}
/// Places and what goes there; no sum to tell whether it is the right game.
fn ips(rom: &[u8], mut p: &[u8]) -> Option<Vec<u8>> {
    let mut out = rom.to_vec();
    let mut take = |n: usize| { let (a, b) = p.split_at_checked(n)?; p = b; Some(a) };
    let big = |b: &[u8]| b.iter().fold(0, |v, &b| v << 8 | b as usize);
    loop {
        let at = take(3)?;
        if at == b"EOF" {
            // The game may be cut there.
            if let Some(n) = take(3) { out.truncate(big(n)); }
            return Some(out);
        }
        let at = big(at);
        let n = big(take(2)?);
        let (n, d) = if n == 0 { (big(take(2)?), take(1)?) } else { (n, take(n)?) };
        if out.len() < at + n { out.resize(at + n, 0); }
        for (o, v) in out[at..at + n].iter_mut().zip(d.iter().cycle()) { *o = *v; }
    }
}
/// A number of BPS and UPS.
fn number(p: &mut &[u8]) -> Option<u64> {
    let (mut v, mut unit) = (0u64, 1u64);
    loop {
        let (&b, rest) = p.split_first()?;
        *p = rest;
        v = v.checked_add((b as u64 & 127).checked_mul(unit)?)?;
        if b & 128 != 0 { return Some(v); }
        unit = unit.checked_mul(128)?;
        v = v.checked_add(unit)?;
    }
}
fn bps(rom: &[u8], mut p: &[u8]) -> Option<Vec<u8>> {
    let p = &mut p;
    let (from, to, note) = (number(p)?, number(p)?, number(p)?);
    if from != rom.len() as u64 || to > MOST { return None; }
    *p = p.get(note as usize..)?;
    let mut out = Vec::with_capacity(to as usize);
    // Where the last copies from the game and from the result ended.
    let mut at = [0i64; 2];
    while !p.is_empty() {
        let v = number(p)?;
        let n = (v >> 2) as usize + 1;
        if n as u64 > to - out.len() as u64 { return None; }
        match v & 3 {
            0 => out.extend(rom.get(out.len()..out.len() + n)?),
            1 => { out.extend(p.get(..n)?); *p = &p[n..]; }
            k => {
                let (d, a) = (number(p)?, &mut at[k as usize - 2]);
                *a = a.checked_add(if d & 1 != 0 { -((d >> 1) as i64) } else { (d >> 1) as i64 })?;
                let start = usize::try_from(*a).ok()?;
                if k == 2 { out.extend(rom.get(start..start.checked_add(n)?)?); }
                // It may read what it has just written.
                else { for i in start..start.checked_add(n)? { out.push(*out.get(i)?); } }
                *a += n as i64;
            }
        }
    }
    (out.len() as u64 == to).then_some(out)
}
fn ups(rom: &[u8], mut p: &[u8]) -> Option<Vec<u8>> {
    let p = &mut p;
    let (from, to) = (number(p)?, number(p)?);
    if from != rom.len() as u64 || to > MOST { return None; }
    let mut out = rom.to_vec();
    out.resize(to as usize, 0);
    let mut at = 0usize;
    while !p.is_empty() {
        at = at.checked_add(number(p)? as usize)?;
        loop {
            let (&x, rest) = p.split_first()?;
            *p = rest;
            // Past the end, only what the game had there.
            if let Some(o) = out.get_mut(at) { *o ^= x; }
            at += 1;
            if x == 0 { break; }
        }
    }
    Some(out)
}

// ---- Choosing ----
/// What a line of the menu does.
#[derive(Clone, PartialEq, Debug)]
pub enum Pick { Play(PathBuf), Ask(Ask), /** The page of the mods to delete. */ Manage, Delete(Vec<PathBuf>), Back }
/// To GameBanana: the mods of the game, the files of a mod, one of them (number, name of the mod, name of the file, and what is kept with it).
#[derive(Clone, PartialEq, Debug)]
pub enum Ask { Mods, Files(u32, String), Install(u32, String, String, About) }
/// What a mod is. `picture`: as `art` looks for it, or nothing.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct About { pub picture: String, pub text: String }
impl About {
    /// Kept beside the patch: the picture on the first line.
    pub fn read(p: &Path) -> About {
        let t = fs::read(p).map(|d| String::from_utf8_lossy(&d).into_owned()).unwrap_or_default();
        match t.split_once('\n') { Some((p, text)) if p.is_empty() || p.starts_with("/img/") => About { picture: p.into(), text: text.into() }, _ => About { picture: String::new(), text: t } }
    }
}
#[derive(Clone, PartialEq, Debug)]
pub struct Item { pub name: String, pub pick: Pick, pub about: About }
#[derive(Clone, PartialEq, Debug)]
pub struct Page { pub title: String, pub list: Vec<Item> }
fn line(name: &str, pick: Pick, text: &str) -> Item { Item { name: name.into(), pick, about: About { picture: String::new(), text: text.into() } } }
/// The words of a page of the site, without its marks.
fn plain(mut html: &str) -> String {
    let mut out = String::new();
    while let Some(c) = html.chars().next() {
        let mut n = c.len_utf8();
        match c {
            '<' => if let Some(end) = html.find('>') {
                n = end + 1;
                let tag = html[1..end].to_ascii_lowercase();
                let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                if matches!(name.as_str(), "br" | "p" | "div" | "li" | "ul" | "ol" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
                    out.truncate(out.trim_end_matches(' ').len());
                    if !out.is_empty() && !out.ends_with("\n\n") { out.push('\n'); }
                    if tag.starts_with("li") { out += "- "; }
                }
            } else { out.push(c); },
            '&' => {
                let known = html[1..].find(';').filter(|&e| e < 9).and_then(|e| {
                    let c = match &html[1..=e] { "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'', "nbsp" => ' ', t => { let t = t.strip_prefix('#')?; char::from_u32(match t.strip_prefix(['x', 'X']) { Some(h) => u32::from_str_radix(h, 16).ok()?, None => t.parse().ok()? })? } };
                    Some((c, e + 2))
                });
                let (c, len) = known.unwrap_or((c, 1));
                n = len;
                out.push(c);
            }
            c if c.is_whitespace() => if !out.ends_with([' ', '\n']) { out.push(' '); },
            c => out.push(c),
        }
        html = &html[n..];
    }
    out.trim().into()
}
/// Text as part of an address.
pub fn code(t: &str) -> String { t.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }

/// Patches at hand: `Game.ips` or `Game - Name.bps` beside the game, or anything in its own folder below `dir`.
pub fn local(e: &Entry, dir: &Path) -> Page {
    let look = |d: &Path| { let mut l: Vec<PathBuf> = fs::read_dir(d).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| is_patch(&p.to_string_lossy())).collect(); l.sort(); l };
    let stem = |p: &Path| p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut all = look(&dir.join(e.id()));
    let ours = !all.is_empty();
    all.extend(look(e.file().parent().unwrap_or(Path::new(""))).into_iter().filter(|p| stem(p).strip_prefix(e.name.as_str()).is_some_and(|r| r.is_empty() || r.starts_with(" - "))));
    let mut list: Vec<_> = all.into_iter().map(|p| Item { name: stem(&p), about: About::read(&p.with_extension("txt")), pick: Pick::Play(p) }).collect();
    list.push(line(tr("CHERCHER SUR GAMEBANANA", "SEARCH GAMEBANANA"), Pick::Ask(Ask::Mods), tr("LES MODS DE CE JEU, AVEC LEUR IMAGE ET LEUR DESCRIPTION.", "THE MODS OF THIS GAME, WITH THEIR PICTURE AND DESCRIPTION.")));
    if ours { list.push(line(tr("SUPPRIMER DES MODS...", "DELETE MODS..."), Pick::Manage, tr("POUR FAIRE DE LA PLACE. LE JEU NE CHANGE PAS.", "TO MAKE ROOM. THE GAME DOES NOT CHANGE."))); }
    Page { title: tr("JOUER AVEC UN MOD", "PLAY WITH A MOD").into(), list }
}

/// "Legend of Zelda, The - The Minish Cap (USA)" and "The Legend of Zelda: The Minish Cap" are the same game.
fn words(title: &str) -> Vec<String> {
    let end = title.find(" (").or(title.find(" [")).unwrap_or(title.len());
    title[..end].to_lowercase().replace('é', "e").replace('\'', "").split(|c: char| !c.is_alphanumeric()).filter(|w| !matches!(*w, "" | "the" | "and" | "version")).map(|w| if w == "six" { "6" } else { w }.to_string()).collect()
}
/// Whether a page of the site is about the game of these words. "Pokemon Red and Blue" stands for two games.
fn about(page: &str, game: &[String]) -> bool {
    if words(page) == game { return true; }
    let Some((a, b)) = page.split_once(" and ").or(page.split_once(" & ")) else { return false };
    let mut a = words(a);
    if a == game { return true; }
    a.pop();
    a.extend(words(b));
    a == game
}
/// Names from the site become names of files: nothing that leads elsewhere.
fn safe(name: &str) -> String { let t: String = name.chars().filter(|c| c.is_alphanumeric() || " -_()".contains(*c)).take(40).collect(); t.trim().into() }

/// Runs away from the window: every step may take a while. `get`: a page of GameBanana.
pub fn answer(e: &Entry, dir: &Path, ask: Ask, get: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<Page, String> {
    let api = |path: &str| get(&format!("/apiv11/{path}")).and_then(|d| Json::read(&String::from_utf8_lossy(&d))).ok_or(tr("GAMEBANANA NE REPOND PAS", "GAMEBANANA DOES NOT ANSWER").to_string());
    let picture = |r: &Json, size: &str| r.at("_aPreviewMedia").at("_aImages").list().first().and_then(|i| {
        let file = match i.at(size).text() { "" => i.at("_sFile").text(), f => f };
        Some(format!("{}/{file}", i.at("_sBaseUrl").text().strip_prefix("https://images.gamebanana.com")?))
    }).unwrap_or_default();
    let records = |j: &Json| -> Vec<(String, u32, String)> { j.at("_aRecords").list().iter().map(|r| (r.at("_sName").text().to_string(), r.at("_idRow").num(), picture(r, "_sFile220"))).filter(|r| r.1 != 0).collect() };
    match ask {
        Ask::Mods => {
            let name = words(&e.name);
            let query = code(&name.join(" "));
            let games = api(&format!("Util/Search/Results?_sModelName=Game&_sOrder=best_match&_sSearchString={query}&_nPage=1&_nPerpage=50"))?;
            let mut list = vec![];
            for (_, id, _) in records(&games).iter().filter(|g| about(&g.0, &name)).take(3) {
                // shortcut: the 200 latest mods of a game, ask for more pages if one ever has more.
                for page in 1..=4 {
                    let l = records(&api(&format!("Mod/Index?_nPerpage=50&_nPage={page}&_aFilters%5BGeneric_Game%5D={id}"))?);
                    let last = l.len() < 50;
                    list.extend(l);
                    if last { break; }
                }
            }
            if list.is_empty() { return Err(tr("AUCUN MOD DE CE JEU SUR GAMEBANANA", "NO MOD OF THIS GAME ON GAMEBANANA").into()); }
            Ok(Page { title: tr("MODS DE GAMEBANANA", "GAMEBANANA MODS").into(), list: list.into_iter().map(|(n, id, picture)| Item { name: n.clone(), pick: Pick::Ask(Ask::Files(id, n)), about: About { picture, text: String::new() } }).collect() })
        }
        Ask::Files(id, title) => {
            let page = api(&format!("Mod/{id}/ProfilePage"))?;
            let text = trf!("DE {}\n{} TELECHARGEMENTS, {} J'AIME\n\n{}", "BY {}\n{} DOWNLOADS, {} LIKES\n\n{}", page.at("_aSubmitter").at("_sName").text(), page.at("_nDownloadCount").num(), page.at("_nLikeCount").num(), plain(page.at("_sText").text()));
            let about = About { picture: picture(&page, "_sFile530"), text };
            // Only what the antivirus of the site found clean and that holds a patch: the contents are known before any download.
            let mut list: Vec<_> = page.at("_aFiles").list().iter().filter(|f| f.at("_sAvResult").text() == "clean").filter_map(|f| {
                let (name, id) = (f.at("_sFile").text(), f.at("_idRow").num());
                let useful = is_patch(name) || name.to_ascii_lowercase().ends_with(".zip") && get(&format!("/apiv11/File/{id}/RawFileList")).is_some_and(|l| String::from_utf8_lossy(&l).lines().any(is_patch));
                useful.then(|| Item { name: format!("{}  {name}", weight(f.at("_nFilesize").num() as u64)), pick: Pick::Ask(Ask::Install(id, title.clone(), name.into(), about.clone())), about: about.clone() })
            }).collect();
            if list.is_empty() { list.push(Item { name: tr("PAS DE PATCH IPS, BPS, UPS", "NO IPS, BPS OR UPS PATCH").into(), pick: Pick::Back, about }); }
            Ok(Page { title, list })
        }
        Ask::Install(id, title, name, about) => {
            let data = get(&format!("/dl/{id}")).ok_or(tr("GAMEBANANA NE REPOND PAS", "GAMEBANANA DOES NOT ANSWER"))?;
            let files = if is_patch(&name) { vec![(name, data)] } else { zip::files(data, is_patch).unwrap_or_default() };
            let to = dir.join(e.id());
            let mut n = 0;
            for (name, d) in files {
                let name = name.rsplit(['/', '\\']).next().unwrap_or("");
                let Some((stem, kind)) = name.trim_end().rsplit_once('.') else { continue };
                // Not a patch after all: a page of the site, for instance.
                if ![&b"PATCH"[..], b"BPS1", b"UPS1"].iter().any(|h| d.starts_with(h)) { continue; }
                let path = to.join(format!("{} - {}.{}", safe(&title), safe(stem), kind.to_ascii_lowercase()));
                if let Err(e) = fs::create_dir_all(&to).and_then(|_| fs::write(&path, &d)) {
                    // A full disk: half a patch is of no use.
                    let _ = fs::remove_file(&path);
                    return Err(trf!("ECRITURE IMPOSSIBLE: {e}", "CANNOT WRITE: {e}"));
                }
                let _ = fs::write(path.with_extension("txt"), format!("{}\n{}", about.picture, about.text));
                n += 1;
            }
            if n == 0 { return Err(tr("PAS DE PATCH DANS CE TELECHARGEMENT", "NO PATCH IN THIS DOWNLOAD").into()); }
            Ok(local(e, dir))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zip::Place;
    fn sealed(mut p: Vec<u8>, rom: &[u8], out: &[u8]) -> Vec<u8> { p.extend(crc(rom).to_le_bytes()); p.extend(crc(out).to_le_bytes()); p.extend(crc(&p).to_le_bytes()); p }

    #[test]
    fn patches() {
        assert_eq!(crc(b"123456789"), 0xCBF4_3926);
        // Two bytes, a repetition past the end, then a cut.
        let p = b"PATCH\0\0\x01\0\x02XY\0\0\x05\0\0\0\x04ZEOF";
        assert_eq!(apply(b"abcdef", p).as_deref(), Ok(&b"aXYdeZZZZ"[..]));
        assert_eq!(apply(b"abcdef", &[&p[..], b"\0\0\x03"].concat()).as_deref(), Ok(&b"aXY"[..]));
        assert!(apply(b"abcdef", &p[..p.len() - 1]).is_err() && apply(b"abcdef", b"<html>").is_err() && apply(b"", b"BPS1").is_err());
        // From the game "ab", new "X", from the game at 4 "ef", then "ef" again and again.
        let out = b"abXefefef";
        let p = sealed([b"BPS1", &[0x86, 0x89, 0x80, 0x84, 0x81, b'X', 0x86, 0x88, 0x8F, 0x86][..]].concat(), b"abcdef", out);
        assert_eq!(apply(b"abcdef", &p).as_deref(), Ok(&out[..]));
        assert_eq!(apply(b"abcdeg", &p), Err("CE PATCH EST POUR UNE AUTRE VERSION DU JEU".into()));
        for k in 0..p.len() { let mut bad = p.clone(); bad[k] ^= 1; assert!(apply(b"abcdef", &bad).is_err()); assert!(apply(b"abcdef", &p[..k]).is_err()); }
        // Odd contents under a right sum: refused, without a crash.
        for a in 0..=255 { for b in 0..=255 { let _ = apply(b"abcdef", &sealed(vec![b'B', b'P', b'S', b'1', 0x86, 0x89, 0x80, a, b, 0xFF], b"abcdef", out)); let _ = apply(b"abcdef", &sealed(vec![b'U', b'P', b'S', b'1', 0x86, 0x88, a, b, 0], b"abcdef", out)); } }
        let p = sealed([b"UPS1", &[0x86, 0x88, 0x81, b'b' ^ b'B', 0, 0x83, b'!', 0][..]].concat(), b"abcdef", b"aBcdef!\0");
        assert_eq!(apply(b"abcdef", &p).as_deref(), Ok(&b"aBcdef!\0"[..]));
        assert_eq!(number(&mut &[0x00, 0x80][..]), Some(128));
    }

    #[test]
    fn answers_of_the_site() {
        let e = Entry { name: "Pokemon - Emerald Version (USA, Europe)".into(), kind: 2, place: Place::File("x.gba".into()), patch: None };
        let get = |p: &str| Some(match p {
            p if p.contains("Search") => { assert!(p.contains("=pokemon%20emerald&")); r#"{"_aRecords":[{"_idRow":1,"_sName":"Pokémon Emerald"},{"_idRow":2,"_sName":"Pokemon Emerald 2"}]}"# }
            p if p.contains("Mod/Index") => { assert!(p.ends_with("=1")); r#"{"_aRecords":[{"_idRow":7,"_sName":"Mon mod","_aPreviewMedia":{"_aImages":[{"_sBaseUrl":"https://images.gamebanana.com/img/ss","_sFile":"a.jpg","_sFile220":"220_a.jpg"}]}}]}"# }
            "/apiv11/Mod/7/ProfilePage" => r#"{"_sText":"Un <b>mod</b><br>&amp; rien","_nDownloadCount":28,"_aSubmitter":{"_sName":"Moi"},"_aPreviewMedia":{"_aImages":[{"_sBaseUrl":"https://images.gamebanana.com/img/ss","_sFile":"a.jpg"}]},"_aFiles":[{"_idRow":8,"_sFile":"a.zip","_nFilesize":2000,"_sAvResult":"clean"},{"_idRow":9,"_sFile":"b.zip","_nFilesize":1,"_sAvResult":"clean"},{"_idRow":10,"_sFile":"c.ips","_nFilesize":1,"_sAvResult":"infected"}]}"#,
            "/apiv11/File/8/RawFileList" => "lis.txt\ndossier/a.BPS\n",
            "/apiv11/File/9/RawFileList" => "jeu.gba",
            _ => return None,
        }.as_bytes().to_vec());
        let dir = Path::new("absent");
        let p = answer(&e, dir, Ask::Mods, &get).unwrap();
        assert_eq!(p.list, [Item { name: "Mon mod".into(), pick: Pick::Ask(Ask::Files(7, "Mon mod".into())), about: About { picture: "/img/ss/220_a.jpg".into(), text: String::new() } }]);
        let p = answer(&e, dir, Ask::Files(7, "Mon mod".into()), &get).unwrap();
        let sheet = About { picture: "/img/ss/a.jpg".into(), text: "DE Moi\n28 TELECHARGEMENTS, 0 J'AIME\n\nUn mod\n& rien".into() };
        assert_eq!(p.list, [Item { name: "2 KO  a.zip".into(), pick: Pick::Ask(Ask::Install(8, "Mon mod".into(), "a.zip".into(), sheet.clone())), about: sheet }]);
        assert_eq!(plain("<p>a &lt;b&gt;</p>\n<ul><li>c&#39;&#x41;<li>d</ul> 1 < 2 & 3 &bidule; é"), "a <b>\n\n- c'A\n- d\n1 < 2 & 3 &bidule; é");
        assert!(answer(&e, dir, Ask::Install(8, "Mon mod".into(), "a.zip".into(), About::default()), &get).is_err());
        assert!(answer(&e, dir, Ask::Install(8, "m".into(), "a.ips".into(), About::default()), &|_| Some(b"<html>".to_vec())).is_err());
        assert_eq!(words("Legend of Zelda, The - The Minish Cap (USA)"), words("The Legend of Zelda: The Minish Cap"));
        for (page, game, yes) in [("Pokemon Red and Blue", "Pokemon - Red Version (USA)", true), ("Pokemon Red and Blue", "Pokemon - Blue Version (USA)", true), ("Pokemon FireRed and LeafGreen", "Pokemon - Red Version", false),
            ("Pokemon Omega Ruby and Alpha Sapphire", "Pokemon - Ruby Version (USA)", false), ("Super Mario Land 2: Six Golden Coins", "Super Mario Land 2 - 6 Golden Coins (USA, Europe)", true), ("Super Mario Land", "Super Mario Land 2 (USA)", false)] { assert_eq!(about(page, &words(game)), yes, "{page} / {game}"); }
        assert_eq!(safe("../..\\C:\\Windows?*"), "CWindows");
    }
}
