# Messen in 3D
@tags messen, Abstand, Winkel, Fläche, Volumen, Radius, Koordinaten
@commands mod.measure view.3d
@see dimensions snaps units

Das Messwerkzeug arbeitet an jedem sichtbaren Körper in 3D. Ein Wert kann als gespeicherte Messung im Modell bleiben.

## steps
1. Das Werkzeug mit `MS` ([[cmd:mod.measure]]) starten und den Modus in der kleinen Leiste wählen.
2. Abstand: zwei Punkte anklicken. Die Markierung zeigt den Fang, `Tab` geht zum nächsten.
3. Lichtes Maß, Winkel, Fläche und Volumen: ebene Flächen oder einen Körper anklicken.
4. Punktkoordinaten nennen X, Y und die Höhe über Ebene null; ein rundes Teil nennt Radius und Durchmesser.
5. Einen gespeicherten Wert anklicken, um ihn auszuwählen und zu kopieren. Die Liste zoomt, löscht und kopiert als Tabelle.

## keys
- `Q` halten - Schnellwert ohne Speichern
- `Tab` - nächster Fang
- `Del` - ausgewählte Messung löschen
- `Esc` - abbrechen

## tips
- Ein Wert mit dem Hinweis „folgt den Bauteilen nicht“ bleibt an seiner Stelle, wenn sich das Modell ändert.
- Verdeckte Punkte sowie ausgeblendete oder durchsichtige Kategorien werden nicht gefangen.
