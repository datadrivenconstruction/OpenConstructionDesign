# Vorhangfassaden
@tags Vorhangfassade, Pfosten, Füllung, Verglasung, Fassade
@context arch.curtain_wall sel:curtain mod.curtain_edit
@commands arch.curtain_wall mod.curtain_edit mass.curtain_by_face
@see walls doors_windows masses

Eine Vorhangfassade ist eine verglaste Fassade aus einem Raster von Segmenten mit Pfosten und Riegeln (vertikale und horizontale Profile) und Füllungen (Glas, Vollfläche, Tür).

## steps
1. `CW` ([[cmd:arch.curtain_wall]]) eingeben und Start und Ende wählen wie bei einer normalen Wand.
2. Das Werkzeug arbeitet wie das Wandwerkzeug: Segmentketten, `A` schaltet einen Bogen um. Der Rasterabstand (U und V) wird in den Eigenschaften der gewählten Vorhangfassade festgelegt.
3. Die Vorhangfassade wählen und [[cmd:mod.curtain_edit]] öffnen: Das Raster segmentweise bearbeiten, Pfosten hinzufügen und entfernen.
4. Pfosten lassen sich fixieren, damit sie bei Änderungen der Wand nicht neu berechnet werden.
5. Den Füllungstyp der gewählten Zelle ändern: Glas, Vollfläche, Tür.
6. Eckverbindungen, Neigung und gekrümmte Vorhangfassaden stehen ebenfalls im Bearbeitungsbereich zur Verfügung.

## keys
- `CW` - Vorhangfassade
- `Tab` - Fänge umschalten, `A` - Bogen / Gerade
- `Enter` - abschließen, `Esc` - beenden
- `Ctrl+Z` - rückgängig

## tips
- Eine Vorhangfassade auf einer Baukörperfläche: [[cmd:mass.curtain_by_face]] ([[topic:mass_by_face]]).
- Fixierte Pfosten bleiben unverändert, bis die Fixierung gelöst wird.
- Für eine Tür in einer Vorhangfassade eine Füllung durch eine Türfüllung ersetzen.
