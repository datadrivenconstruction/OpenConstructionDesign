# Materialien und Objektstile
@tags Material, Objektstile, Farbe, Schraffur
@context mgr.materials mgr.object_styles
@commands mgr.materials mgr.object_styles view.filters
@see wall_layers visibility

Ein Material legt Farbe und Muster einer Schicht fest; ein Objektstil legt Linien und Füllung einer Kategorie in Ansichten fest.

## steps
1. Die Materialliste des Projekts: [[cmd:mgr.materials]]. Materialien werden über die Schichten eines Typs zugewiesen ([[topic:wall_layers]]).
2. Einer Schicht in einem Typ ein Material zuweisen ([[topic:wall_layers]]).
3. Linienstärken und Farben je Kategorie: [[cmd:mgr.object_styles]].
4. Sichtbarkeitsfilter: [[cmd:view.filters]].
5. Formflächen erhalten Materialien mit "Einfärben" ([[cmd:mass.paint]]).
6. Das Ergebnis in Grundriss, Schnitt und 3D prüfen: Schraffuren hängen vom Maßstab ab.

## keys
- `Ctrl+Z` - rückgängig

## tips
- Ein Material, viele Schichten: an einer Stelle ändern.
