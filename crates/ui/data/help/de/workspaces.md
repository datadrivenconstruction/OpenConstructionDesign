# Oberflächen und Bereichslayouts
@tags Oberfläche, Layout, Arbeitsbereich, Bereiche
@context ui.layout.settings ui.layout.next ui.layout.prev ui.layout.set.1 ui.layout.set.2 ui.layout.set.3 ui.layout.set.4 ui.layout.set.5 view.ui ui.layout.back
@commands ui.layout.settings ui.layout.next ui.layout.prev ui.layout.set.1 ui.layout.set.2 ui.layout.set.3 ui.layout.set.4 ui.layout.set.5
@see interface shortcuts

Es gibt fünf fertige Oberflächen: "Klassische Multifunktionsleiste", "Kontextbezogen", "Grundriss + 3D", "Fokus" und "Modell + Tabelle". Mit einer Tastenkombination lässt sich je nach Aufgabe zwischen ihnen wechseln.

Bereiche klappen mit `Ctrl+B` (Projektbrowser), `Ctrl+Alt+B` (Eigenschaften) und `Ctrl+Alt+I` (Prüfungen) zu Leisten zusammen; `Ctrl+Shift+F1` blendet alles außer der Modellansicht aus. In einem schmalen Fenster (unter 1280 px) klappen die Eigenschaften von selbst zu einer Leiste zusammen und kehren zurück, sobald Platz ist.

## steps
1. `Ctrl+Alt+1`...`Ctrl+Alt+5` drücken, um eine Oberfläche zu wählen ([[cmd:ui.layout.set.1]] - [[cmd:ui.layout.set.5]]).
2. Durchschalten: `Ctrl+Alt+L` ([[cmd:ui.layout.next]]) vorwärts, `Ctrl+Alt+Shift+L` ([[cmd:ui.layout.prev]]) zurück.
3. "Grundriss + 3D" eignet sich zum Zeichnen mit Volumenkontrolle; "Modell + Tabelle" eignet sich für Daten; "Fokus" entfernt alles Überflüssige.
4. Oberflächeneinstellungen - [[cmd:ui.layout.settings]]: Dichte, Bereiche, Multifunktionsleiste.
5. Mehrere Ansichten können in Registerkarten geöffnet sein; die Auswahl wird zwischen ihnen geteilt.

## keys
- `Ctrl+Alt+1`...`5` - Oberflächen
- `Ctrl+Alt+L` / `Ctrl+Alt+Shift+L` - nächste / vorherige

## tips
- Die Auswahl ist über nebeneinander angeordnete Ansichten synchronisiert: Grundriss, 3D und eine Tabelle nebeneinander halten.
- Die gewählte Oberfläche wird zwischen den Starts gespeichert.
