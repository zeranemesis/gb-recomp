# gb-recomp

Jeux Game Boy, Game Boy Color et Game Boy Advance recompilés en code natif x86-64, entièrement en mémoire.
Un seul programme, sans installation : `target/release/gb-recomp.exe`.

- Double-clic : le lanceur. Choisir le dossier des jeux (`.gb`, `.gbc`, `.gba`, `.zip`, et zip dans un zip) : rien n'est extrait.
- Ou déposer un jeu, un zip ou un dossier sur le programme.
- Échap : menu, réglages, touches. F5 / F7 : sauver / charger l'état (6 emplacements avec leur image, à choisir dans le menu).
  Tab : accéléré. Retour arrière : remonter le temps. Les jeux s'ouvrent en plein écran ; F11 pour en sortir ou y revenir.
- Manettes Xbox et autres : gâchettes pour accélérer et remonter le temps, Select + Start pour le menu.
- Une sauvegarde `.sav` ou `.srm` à côté du jeu est reprise la première fois ; elle n'est jamais modifiée.

## Mods

Dans le lanceur, choisir un jeu puis MODS. Patchs IPS, BPS et UPS, appliqués en mémoire : le jeu d'origine n'est jamais modifié,
et chaque mod a ses propres sauvegardes et états. Un mod peut venir :

- de GameBanana : le lanceur cherche le jeu, liste ses mods, et ne télécharge que le fichier choisi ;
- d'ailleurs : poser `Jeu.ips` ou `Jeu - Nom.bps` à côté du jeu, ou n'importe quel nom dans `%APPDATA%\gb-recomp\mods\Jeu.gba`.

Un BPS ou un UPS refuse un jeu d'une autre version ; un IPS ne peut pas le savoir. Non gérés : xdelta, archives 7z et rar.

## Réglages

Améliorations : filtres (xBR, télé, écran LCD), rotations de la GBA dessinées en ×2 ou ×4, couleurs vives ou comme la console,
palettes de la première Game Boy, son de la GBA adouci, images jouées en avance pour réduire le temps de réponse.

Le programme n'est pas signé : un antivirus peut le bloquer au premier lancement.

Seul dossier écrit : `%APPDATA%\gb-recomp` (réglages, sauvegardes, états, mods, images).

## Jaquettes

Celles du projet libretro, sur GitHub : pour chaque jeu affiché, le lanceur y demande l'image de son nom, puis la garde en petit
(environ 100 Ko). Sans image, il dessine la cartouche. Le réglage « JAQUETTES (INTERNET) » arrête ces demandes.

## Espace disque

Réglages du lanceur, « ESPACE DISQUE » : place prise par les images, les mods, les états et les sauvegardes. Les images s'effacent
d'un coup et ne dépassent pas une limite (250 Mo au départ, les plus anciennes partent d'abord) ; les mods et les états se
suppriment un par un, après confirmation et sans corbeille. Le programme n'efface jamais la sauvegarde d'un jeu.

## RetroAchievements

Réglages, RETROACHIEVEMENTS : nom et mot de passe du compte. Le mot de passe est envoyé une fois au site, jamais écrit ;
le jeton reçu est gardé en clair dans les réglages, et « SE DECONNECTER » l'efface. Sans compte, rien n'est envoyé à RetroAchievements.
Mode « softcore » seulement. Un succès gagné sans réseau est gardé et envoyé plus tard.
Le site ne connaît pas ce programme : il peut refuser les succès tant qu'il ne l'a pas accepté.

## Comment

| Fichier | Rôle |
|---|---|
| `gb.rs`, `gba.rs` | plan mémoire, horloge, registres, cartouches des deux familles |
| `sm83.rs`, `arm.rs` | traducteurs des deux processeurs |
| `jit.rs`, `asm.rs` | code natif en mémoire et liens entre blocs ; assembleur x64 |
| `gpu.rs`, `psg.rs`, `music.rs`, `bios.rs` | image, son, mélangeur de musique et fonctions du BIOS |
| `console.rs`, `filter.rs`, `ui.rs`, `win.rs`, `zip.rs` | états, filtres, menus, fenêtre, archives |
| `disk.rs` | place prise sur le disque, suppressions |
| `art.rs`, `image.rs` | jaquettes, badges des succès et images des mods |
| `mods.rs` | patchs, et recherche sur GameBanana |
| `ra.rs`, `net.rs` | règles des succès ; échanges avec les sites |

Aucune instruction d'un jeu n'est interprétée : chaque bloc est traduit à sa première exécution.

## Construire et vérifier

    cargo build --release
    cargo test --release
    target\release\gb-recomp.exe --bench jeu.gba 600 image.bmp

Essayer tout seul chaque jeu d'un dossier : `gb-recomp.exe --essai dossier_des_jeux dossier_du_rapport [images par jeu]`. Le programme
appuie sur les boutons, repart des écrans les moins vus, et note dans `rapport.tsv` les plantages, blocages, écrans vides ou figés
et lenteurs. Interrompu, il reprend où il en était. Il ne finit pas les jeux et ne juge ni l'image ni le son.

Non géré : câble entre deux consoles, Super Game Boy, classements et mode « hardcore » de RetroAchievements.

## Licence

Logiciel libre, sous licence [GPL-3.0 ou ultérieure](LICENSE). Travaux repris : [LICENCES-TIERS.txt](LICENCES-TIERS.txt).
