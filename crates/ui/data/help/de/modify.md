# Ändern: verschieben, kopieren, drehen und mehr
@tags ändern, verschieben, kopieren, drehen, spiegeln, Anordnung, ausrichten, versetzen, stutzen
@context mod.move mod.copy mod.rotate mod.scale mod.mirror mod.mirror_draw mod.array mod.offset mod.trim mod.split mod.align mod.extend mod.match mod.delete mod.cut_geom
@commands mod.move mod.copy mod.rotate mod.scale mod.mirror mod.mirror_draw mod.array mod.offset mod.trim mod.split mod.align mod.extend mod.match mod.delete
@see selection snaps undo_history clipboard

Änderungsbefehle wirken auf die aktuelle Auswahl: zuerst Elemente wählen, dann den Befehl ausführen. Verbindungen, Öffnungen und Bemaßungen werden automatisch neu berechnet, das Ergebnis ist ein einzelner Verlaufseintrag.

## steps
1. Einen Befehl ausführen; er fragt die Auswahl selbst ab ("Elemente wählen, `Enter` - fertig"), oder die zuvor gewählten Elemente verwenden ([[topic:selection]]).
2. Befehle: [[cmd:mod.move]] (`MV`), [[cmd:mod.copy]] (`CO`), [[cmd:mod.rotate]] (`RO`), [[cmd:mod.mirror]] (`MM`), [[cmd:mod.array]] (`AR`).
3. Den Basispunkt und den zweiten Punkt wählen - oder eine Zahl eingeben: Abstand (verschieben), Winkel (drehen), Anzahl (Anordnung). Die Optionsleiste enthält "Kopieren", "Einschränken", "Mehrfach", "Anzahl", "Bis zum letzten", "Radial".
4. Wände: [[cmd:mod.align]] (`AL`, Bezugslinie wählen, dann die Wand), [[cmd:mod.offset]] (`OF`, Seite anklicken, Abstand eingeben), [[cmd:mod.trim]] (`TR`, an Ecke stutzen), [[cmd:mod.extend]] (`EX`, Begrenzung wählen, dann Wände), [[cmd:mod.split]] (`SL`, einen Punkt anklicken oder den Abstand vom Ende eingeben).
5. Mit `Enter` oder einem Klick bestätigen. Spiegeln an einer gezeichneten Achse - [[cmd:mod.mirror_draw]] (`DM`); das Original bleibt mit der Option "Kopieren" erhalten.
6. Die Auswahl löschen - [[cmd:mod.delete]] (`DE`, `Del`).

## keys
- `MV` `CO` `RO` `MM` `DM` - verschieben, kopieren, drehen, spiegeln (Achse wählen / Achse zeichnen)
- `AR` - Anordnung, `OF` - versetzen, `AL` - ausrichten
- `TR` / `EX` / `SL` - stutzen, verlängern, teilen
- `Space` - beim Drehen: neuen Drehpunkt wählen
- `Del` - löschen

## tips
- Gewählte Elemente lassen sich auch ohne Befehl an ihren Griffen verschieben.
- Fänge (`Tab`) funktionieren in allen Änderungsbefehlen: [[topic:snaps]].
