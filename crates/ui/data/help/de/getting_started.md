# Erste Schritte
@tags Start, Tutorial, Beispiel, Anfänger, Einstieg, Onboarding
@context help.tutorial help.sample help.whats_new
@commands help.tutorial help.sample help.whats_new app.help app.palette
@see interface walls doors_windows schedules export

Am schnellsten gelingt der Einstieg mit dem interaktiven Tutorial "Erste Schritte" ([[cmd:help.tutorial]]): sechs kurze Lektionen - Oberfläche, Wände, Türen und Fenster, Wand nach Raumkontur mit Rückgängig, Geschosse und Dach, Bemaßung und Ansichten. Wer zuerst ein fertiges Modell ansehen möchte, öffnet das Beispielhaus mit zwei Geschossen ([[cmd:help.sample]]).

Die Hilfe ist immer zur Hand: `F1` öffnet das Thema zum aktiven Werkzeug, zum gewählten Element oder zur aktuellen Ansicht.

## steps
1. [[cmd:help.tutorial]] starten und den Hinweisen folgen - die Schritte werden automatisch geprüft.
2. Wände zeichnen: `WA` ([[cmd:arch.wall]]) eingeben, Punkte anklicken, `Enter` beendet die Kette, `Esc` verlässt den Befehl. Details: [[topic:walls]].
3. Tür und Fenster platzieren: `DO` und `WN`, mit dem Cursor über eine Wand fahren und klicken ([[topic:doors_windows]]).
4. Geschoss, Decke, Räume und Dach hinzufügen: [[topic:levels]], [[topic:floors]], [[topic:rooms_areas]], [[topic:roofs]].
5. 3D (`Ctrl+3`) und einen Schnitt öffnen ([[topic:views_3d]], [[topic:sections_elevations]]).
6. Die Listentabelle in der Oberfläche "Modell + Tabelle" (`Ctrl+Alt+5`) ansehen: [[topic:schedules]]; Dateien austauschen: [[topic:export]].
7. Fehler gemacht? `Ctrl+Z`. Jede Aktion lässt sich rückgängig machen, siehe [[topic:undo_history]].

## keys
- `F1` - kontextbezogene Hilfe
- `Ctrl+K` - Palette: ein beliebiges Wort aus einem Befehlsnamen eintippen
- `Esc` - einen Schritt zurück oder Befehl verlassen
- `Ctrl+Z` / `Ctrl+Y` - rückgängig und wiederholen

## tips
- Befehle werden durch zwei nacheinander innerhalb von 0,8 s getippte lateinische Buchstaben aufgerufen (`WA`, `DO`); bei anderen Tastaturlayouts funktionieren dieselben physischen Tasten.
- Das Beispielhaus eignet sich gut zum Kennenlernen der Listentabelle und der Abfragen: Es enthält jede Elementkategorie.
- Was sich in dieser Version geändert hat: [[cmd:help.whats_new]].
