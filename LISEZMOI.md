# gb-recomp

Jeux Game Boy, Game Boy Color et Game Boy Advance recompilés en code natif x86-64, entièrement en mémoire.
Un seul programme, sans installation : `target/release/gb-recomp.exe`.

- Double-clic : le lanceur. Choisir le dossier des jeux (`.gb`, `.gbc`, `.gba`, `.zip`, et zip dans un zip) : rien n'est extrait.
- Ou déposer un jeu, un zip ou un dossier sur le programme.
- Échap : menu, réglages, touches. F5 / F7 : sauver / charger l'état (6 emplacements avec leur image, à choisir dans le menu).
  Tab : accéléré. Retour arrière : remonter le temps. F11 : plein écran.
- Manettes Xbox et autres : gâchettes pour accélérer et remonter le temps, Select + Start pour le menu.
- Une sauvegarde `.sav` ou `.srm` à côté du jeu est reprise la première fois ; elle n'est jamais modifiée.

Améliorations : filtres (xBR, télé, écran LCD), rotations de la GBA dessinées en ×2 ou ×4, couleurs vives ou comme la console,
palettes de la première Game Boy, son de la GBA adouci, images jouées en avance pour réduire le temps de réponse.

Le programme n'est pas signé : un antivirus peut le bloquer au premier lancement.

Seul dossier écrit : `%APPDATA%\gb-recomp` (réglages, sauvegardes, états).

## RetroAchievements

Réglages, RETROACHIEVEMENTS : nom et mot de passe du compte. Le mot de passe est envoyé une fois au site, jamais écrit ;
le jeton reçu est gardé en clair dans les réglages, et « SE DECONNECTER » l'efface. Sans compte, rien n'est envoyé sur Internet.
Mode « softcore » seulement. Un succès gagné sans réseau est gardé et envoyé plus tard.
Le site ne connaît pas ce programme : il peut refuser les succès tant qu'il ne l'a pas accepté.

## Comment

| Fichier | Rôle |
|---|---|
| `gb.rs`, `gba.rs` | plan mémoire, horloge, registres, cartouches des deux familles |
| `sm83.rs`, `arm.rs` | traducteurs des deux processeurs |
| `jit.rs`, `asm.rs` | code natif en mémoire et liens entre blocs ; assembleur x64 |
| `gpu.rs`, `psg.rs`, `music.rs`, `bios.rs` | image, son, mélangeur de musique et fonctions du BIOS |
| `console.rs`, `filter.rs`, `ui.rs`, `win.rs`, `zip.rs`, `png.rs` | états, filtres, menus, fenêtre, archives, images |
| `ra.rs`, `net.rs` | règles des succès ; échanges avec le site |

Aucune instruction d'un jeu n'est interprétée : chaque bloc est traduit à sa première exécution.

## Construire et vérifier

    cargo build --release
    cargo test --release
    target\release\gb-recomp.exe --bench jeu.gba 600 image.bmp

Non géré : câble entre deux consoles, Super Game Boy, classements et mode « hardcore » de RetroAchievements.
