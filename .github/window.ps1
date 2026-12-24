# Drives the real program with the keyboard: list, search, game, states, rewind, pause, settings, and a game given directly.
param($exe, $roms, $out)
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type 'using System; using System.Runtime.InteropServices; public class U { [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,int[] r); public static bool Full(IntPtr h){ var r=new int[4]; GetWindowRect(h,r); var s=System.Windows.Forms.Screen.PrimaryScreen.Bounds; return r[0]==0&&r[1]==0&&r[2]==s.Width&&r[3]==s.Height; } [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h,int x,int y,int w,int g,bool r); [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h); [DllImport("user32.dll")] public static extern void keybd_event(byte k,byte s,uint f,UIntPtr e); }' -ReferencedAssemblies System.Windows.Forms, System.Drawing
$cfg = "$env:APPDATA\gb-recomp"; New-Item -ItemType Directory -Force $cfg | Out-Null
[IO.File]::WriteAllText("$cfg\reglages.txt", "dossier=$roms`n")
$bad = 0
# A mod beside its game: one letter of its title.
[IO.File]::WriteAllBytes("$roms\cgb-acid2 - essai.ips", [byte[]](0x50,0x41,0x54,0x43,0x48, 0,1,0x34, 0,1, 0x41, 0x45,0x4F,0x46))
# A free game under a well-known name: its cover and its mods come from the Internet. And a save that must stay.
Copy-Item "$roms\stripes.gba" "$roms\Pokemon - Emerald Version (USA, Europe).gba"
New-Item -ItemType Directory -Force "$cfg\sauvegardes" | Out-Null; [IO.File]::WriteAllText("$cfg\sauvegardes\cgb-acid2.gbc.sav", 'x')
function Key($k) { [U]::keybd_event($k,0,0,[UIntPtr]::Zero); Start-Sleep -m 60; [U]::keybd_event($k,0,2,[UIntPtr]::Zero); Start-Sleep -m 160 }
function Shot($name) { $b = New-Object Drawing.Bitmap 976, 579; $g = [Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0, 0, 0, 0, $b.Size); $b.Save("$out-$name.png") }
function Check($what, $ok) { "FENETRE ${what}: $(if ($ok) { 'ok' } else { $script:bad++; 'ECHEC' })" }
function Front($p) {
    foreach ($i in 1..20) { $p.Refresh(); if ($p.HasExited -or $p.MainWindowHandle -ne 0) { break }; Start-Sleep -m 500 }
    Check 'ouverte' (!$p.HasExited -and $p.MainWindowHandle -ne 0)
    [void][U]::MoveWindow($p.MainWindowHandle, 0, 0, 976, 579, $true); [void][U]::SetForegroundWindow($p.MainWindowHandle); Start-Sleep 1
}
function State($n) { Test-Path "$cfg\sauvegardes\cgb-acid2.gbc.$n.etat" }
$p = Start-Process $exe -PassThru; Front $p; Start-Sleep 1; Shot '1-liste'
foreach ($k in 67,71,66) { Key $k }; Start-Sleep 1; Shot '2-recherche'
Key 13; Shot '3-actions'; Key 13; Start-Sleep 2; Shot '4-jeu'; Check 'jeu en plein ecran' ([U]::Full($p.MainWindowHandle))
Key 122; Start-Sleep 1; Check 'F11 en sort' (![U]::Full($p.MainWindowHandle)); Key 122; Start-Sleep 1; Check 'F11 y revient' ([U]::Full($p.MainWindowHandle))
Key 118; Shot '5-aucun-etat'; Key 116; Shot '6-sauve'; Start-Sleep 1; Check 'etat sauve (F5)' (State 1)
# Another place, from the menu, in the middle of a slide.
Key 27; Shot '7-pause'; Key 40; Key 13; Key 39; Shot '8-cartes'; Start-Sleep 1; Key 13; Start-Sleep 2; Check 'etat sauve (menu)' (State 2)
Key 118; Shot '9-charge'; Start-Sleep 2
foreach ($k in 9, 8) { [U]::keybd_event($k,0,0,[UIntPtr]::Zero); Start-Sleep 1; Shot "10-touche-$k"; [U]::keybd_event($k,0,2,[UIntPtr]::Zero); Start-Sleep -m 200 }
# LCD filter, through the settings.
Key 27; foreach ($i in 1..3) { Key 38 }; Key 13; Key 40; Key 40; Key 37; Shot '11-reglages'; Key 27; Key 27; Start-Sleep 1; Shot '12-lcd'
$c = $p.TotalProcessorTime.TotalSeconds; Start-Sleep 4; $p.Refresh()
"FENETRE processeur {0:n1} % d'un coeur, memoire {1:n1} Mo" -f (($p.TotalProcessorTime.TotalSeconds - $c) * 25), ($p.WorkingSet64 / 1MB)
Key 27; Key 38; Key 13; Start-Sleep 2; Check 'retour au lanceur' (!$p.HasExited); Check 'lanceur en fenetre' (![U]::Full($p.MainWindowHandle)); Shot '13-retour'
# The same game with its mod: the last line of the menu, then the first patch.
Key 13; Key 38; Key 13; Shot '13a-mods'; Key 13; Start-Sleep 2; Key 116; Shot '13b-mod'; Start-Sleep 1
Check 'mod et ses propres etats' (Test-Path "$cfg\sauvegardes\cgb-acid2 + cgb-acid2 - essai.gbc.1.etat")
Key 27; Key 38; Key 13; Start-Sleep 1
Key 27; foreach ($k in 80,79,75,69) { Key $k }; Start-Sleep 8; Shot '13c-jaquette'
Check 'jaquette recue' (Test-Path "$cfg\images\GBA\Pokemon*.img")
Key 13; Key 38; Key 13; Key 13; Start-Sleep 8; Shot '13d-mods'; Key 13; Start-Sleep 8; Shot '13e-fiche'; Key 27; Key 27; Key 27
# Disk: the states of the first game, then every picture.
Key 9; Key 38; Key 13; Start-Sleep 1; Shot '13f-disque'; foreach ($i in 1..3) { Key 40 }; Key 13; Shot '13g-etats'
Key 13; Check 'suppression confirmee' (State 1); Key 13; Start-Sleep 1
Check 'etats supprimes' (!(State 1) -and !(State 2)); Check 'etat du mod et sauvegarde gardes' ((Test-Path "$cfg\sauvegardes\cgb-acid2 + *.etat") -and (Test-Path "$cfg\sauvegardes\cgb-acid2.gbc.sav"))
Key 27; foreach ($i in 1..3) { Key 38 }; Key 13; Key 13; Start-Sleep 2; Check 'images effacees' (!(Test-Path "$cfg\images\*\*.img")); Shot '13h-disque'; Key 27
[void]$p.CloseMainWindow(); Check 'fermeture' ($p.WaitForExit(5000) -and $p.ExitCode -eq 0)
$t = [IO.File]::ReadAllText("$cfg\reglages.txt")
Check 'reglages gardes' ($t.Contains('recent=cgb-acid2.gbc') -and $t.Contains('filtre=3') -and $t.Contains($roms))
Check 'aucun fichier a moitie ecrit' (!(Test-Path "$cfg\sauvegardes\*.tmp"))
# A game of each other console, given as a file.
foreach ($r in (Get-ChildItem $roms -Recurse -Include 'dmg-acid2.gb', 'stripes.gba')) {
    $p = Start-Process $exe "`"$($r.FullName)`"" -PassThru; Front $p; Start-Sleep 1; Shot "14-$($r.BaseName)"
    [void]$p.CloseMainWindow(); Check "fermeture $($r.Name)" ($p.WaitForExit(5000) -and $p.ExitCode -eq 0)
}
Check 'le lanceur reste en fenetre' ([IO.File]::ReadAllText("$cfg\reglages.txt").Contains('plein_ecran=0'))
exit $bad
