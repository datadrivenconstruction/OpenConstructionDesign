# Wandprofil und Anbindung der Oberkante
@tags Profil, Wandoberkante, ans Dach anbinden, Giebel, Wandfuß
@context ctx.wall.profile ctx.wall.attach ctx.wall.detach
@commands ctx.wall.profile ctx.wall.attach ctx.wall.detach mod.wall_edit
@see walls roofs floors levels

Eine Wand muss nicht rechteckig sein: Ihre Oberkante lässt sich an ein Dach, eine Decke oder ein Geschoss anbinden, und ihre Ansichtskontur von Hand bearbeiten (Giebel, Aussparungen, Nuten).

## steps
1. Eine Wand (oder mehrere) wählen.
2. Um Oberkante oder Unterkante anzubinden, [[cmd:ctx.wall.attach]] ("Oberkante/Unterkante anbinden") ausführen und ein Dach, eine Decke oder ein Geschoss wählen.
3. Die Oberkante folgt nun der gewählten Fläche: Ändert sich das Dach, wird die Wand neu aufgebaut.
4. Lösen mit [[cmd:ctx.wall.detach]] ("Oberkante lösen").
5. Eine freie Kontur: eine Wand wählen und [[cmd:ctx.wall.profile]] ("Profil bearbeiten") ausführen. Von einem Rechteck, Giebel oder einer Schräge ausgehen, die Punkte in der Vorschau ziehen oder eingeben, Punkte hinzufügen oder entfernen, dann "Anwenden" - ein Rückgängig-Schritt. "Profil entfernen" bringt das Rechteck zurück.

## keys
- `Ctrl+Z` - rückgängig

## tips
- Der Wandfuß lässt sich an eine Geschossdecke anbinden, die Oberkante an die darüberliegende Decke oder an ein Dach.
- Giebelwände entstehen durch das Anbinden der Oberkante an ein geneigtes Dach ([[topic:roofs]]).
