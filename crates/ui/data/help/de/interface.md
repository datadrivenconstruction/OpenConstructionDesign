# Die Oberfläche des Editors
@tags Oberfläche, Multifunktionsleiste, Projektbrowser, Eigenschaften, Registerkarten, Bereiche, Layout
@context app.help panel.browser panel.properties view.tabs view.tile view.maximize view.close view.next view.goto view.sync_sel mgr.settings panel.ribbon panel.status field.property
@commands app.help panel.browser panel.properties panel.issues view.goto view.next view.close view.tabs view.tile view.sync_sel view.section_here mgr.settings
@see getting_started workspaces shortcuts command_palette

Das Editorfenster hat eine Titelleiste (der Projektname öffnet das Menü "Datei", `Alt+F`), eine Befehlsleiste mit Suchfeld (`Ctrl+K`), einen Projektbrowser, eine Zeichenfläche mit Ansichten (Grundriss, 3D, Schnitt, Planblatt), einen Eigenschaftenbereich und eine Statusleiste. Welche Bereiche sichtbar sind, hängt von der gewählten Oberfläche ab ([[topic:workspaces]]); jeder Befehl lässt sich über die Palette [[cmd:app.palette]] finden.

Ansichten öffnen sich in Registerkarten über der Zeichenfläche. [[cmd:view.goto]] listet alle Ansichten des Projekts (Grundrisse, 3D, Schnitte, Ansichten, Zeichenansichten, Planblätter): einen Teil des Namens eintippen, `Enter` öffnet die markierte Ansicht. [[cmd:view.next]] schaltet durch die geöffneten Registerkarten und zurück zum Grundriss, [[cmd:view.close]] schließt die geöffnete Schnitt- oder Ansichtsregisterkarte. [[cmd:view.tabs]] hält die Registerleiste mit den Grundriss- und 3D-Registern oben, auch wenn kein Schnitt geöffnet ist. [[cmd:view.tile]] (`WT`) zeigt den Grundriss neben 3D oder neben dem geöffneten Schnitt; bei aktivem [[cmd:view.sync_sel]] wird eine Auswahl in einer der beiden Ansichten in der anderen ins Bild gebracht, und eine Auswahl im Browser, in einer Tabelle oder in der Palette in beiden. [[cmd:view.section_here]] erzeugt einen Schnitt durch den aktuellen Blickpunkt über das gesamte Modell und öffnet ihn: aus der Grundrissmitte nach Norden, entlang der 3D-Kamera oder quer zum geöffneten Schnitt; `Ctrl+Z` entfernt ihn. In der Oberfläche "Modell + Tabelle" liegt die Listentabelle neben dem Modell, und die Auswahl wird mit dem Grundriss geteilt.

**Oberfläche einklappen:** `Ctrl+B` klappt den Projektbrowser ein oder aus, `Ctrl+Alt+B` die Eigenschaften, `Ctrl+Alt+I` den Prüfungsbereich. Ein eingeklappter Bereich hinterlässt eine schmale Leiste mit seinem Namen: darauf klicken oder den Zeiger darauf ruhen lassen, um den Bereich wieder zu öffnen; ein Doppelklick auf den Rand eines Bereichs klappt ihn ein. `Ctrl+F1` schaltet die Multifunktionsleiste zwischen voll, nur Register und ausgeblendet um; `Ctrl+Alt+O` und `Ctrl+Alt+U` blenden die Optionsleiste und die Statusleiste ein oder aus. `Ctrl+Shift+F1` lässt nur die Modellansicht auf dem Bildschirm; `Esc` oder dieselben Tasten bringen die Oberfläche zurück. `F11` maximiert das Fenster. Dieselben Befehle stehen auf der Registerkarte "Ansicht".

## steps
1. Der Projektbrowser zeigt den Baum aus Geschossen, Schnitten, Ansichten, Planblättern und Listen. Ein Doppelklick öffnet eine Ansicht in einer Registerkarte.
   In der Zeile einer Ansicht oder eines Geschosses öffnet `Enter` sie, `F2` benennt sie um und `Del` löscht sie (ein Rückgängig-Schritt); dieselben Befehle stehen im Kontextmenü der Zeile und in der Palette.
2. In der Multifunktionsleiste eine Registerkarte ("Architektur", "Tragwerk", "Formen", "Daten", ...) und ein Werkzeug wählen. Die Auswahl eines Elements zeigt die Registerkarte "Ändern | Kategorie".
3. Der Eigenschaftenbereich zeigt die Parameter und den Typ der Auswahl.
4. Die Statusleiste zeigt den Hinweis zum aktiven Werkzeug (Schritte und Tasten); eingegebene Zahlen erscheinen neben dem Cursor.
5. Die Statusleiste zeigt außerdem den Autosave-Status und den Warnungszähler.
6. Anderer Bereichssatz gewünscht? Die Oberfläche wechseln, siehe [[topic:workspaces]].

## keys
- `F1` - Hilfe zum aktiven Werkzeug oder zur Auswahl
- `Ctrl+K` - Befehlspalette
- `Ctrl+,` - Einstellungen

## tips
- Befehl nicht mehr auffindbar? `Ctrl+K` drücken und ein beliebiges Wort seines Namens eintippen.
- Einstellungen für Sprache, Design und Dichte stehen in [[cmd:mgr.settings]] (`Ctrl+,`).
- Auf ein Werkzeug, Fenster oder Feld zeigen oder es fokussieren und `F1` drücken öffnet die zugehörige Hilfe; die Schaltfläche `?` in der Kopfzeile eines Fensters tut dasselbe. Die Dichte der Oberfläche (kompakt, normal, komfortabel, Touch) wählen Sie in den Einstellungen, den Rundgang starten Sie im Hilfefenster.
