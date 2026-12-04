# Verknüpfte Modelle
@tags Verknüpfung, Xref, externes Modell, verknüpftes Modell
@context mgr.links
@commands mgr.links view.diff
@see import_rvt import_ifc checks_compare

Eine Verknüpfung bindet ein externes Modell (`.rvt`, `.ifc`, `.dwg`) als schreibgeschützten Hintergrund ein: Es ist sichtbar, kann gefangen und für Kollisionsprüfungen genutzt, aber nicht bearbeitet werden.

## steps
1. `LK` ([[cmd:mgr.links]]) öffnen und eine Datei hinzufügen.
2. Die Position festlegen: gemeinsame Koordinaten, Ursprung oder ein Punkt.
3. Die Sichtbarkeit der Verknüpfung in den benötigten Ansichten aktivieren.
4. Beim Erstellen eigener Elemente an ihren Linien und Flächen fangen.
5. Ändert sich die Quelldatei, die Verknüpfung neu laden und die Versionen vergleichen: [[cmd:view.diff]].
6. Die Verknüpfung entfernen, wenn sie nicht mehr benötigt wird - das Projektmodell bleibt unverändert.

## keys
- `LK` - verknüpfte Modelle
- `Tab` - an Elementen der Verknüpfung fangen
- `Esc` - beenden

## tips
- Verknüpfungen sind nicht Teil der eigenen Listen, nehmen aber an Kollisionsprüfungen teil ([[topic:clash]]).
- Für einen gemeinsamen Ursprung die Georeferenzierung nutzen: [[topic:coordinates]].
- Eine schwere Verknüpfung verlangsamt eine Ansicht - dort ausschalten, wo sie nicht benötigt wird.
