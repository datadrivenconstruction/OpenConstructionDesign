# Planblätter und Planausschnitte
@tags Planblatt, Planausschnitt, Plankopf, Papier, A1
@context view.sheet view.place view.sheet_set view.sheets_for_levels view:sheet
@commands view.sheet view.place view.sheet_set view.sheets_for_levels
@see printing sections_elevations schedules

Ein Planblatt ist eine Zeichnungsseite im Standardformat (A0-A4, ANSI A-E), auf der Ansichten platziert werden: Geschossgrundrisse, Schnitte, Ansichten und Listen. Jede Platzierung ist ein Planausschnitt mit eigenem Maßstab.

## steps
1. Ein Planblatt erstellen: `SS` ([[cmd:view.sheet]]) - das Fenster "Neues Planblatt": Nummer, Name, Papier und Ausrichtung, Plankopf (ISO 7200 oder GOST R 21.101).
2. Eine Ansicht platzieren: `PV` ([[cmd:view.place]]) oder die Schaltfläche "Ansicht platzieren" - einen Geschossgrundriss, einen Schnitt, eine Ansicht oder eine Liste wählen und die Position auf dem Planblatt anklicken.
3. Den Planausschnitt wählen: Maßstab festlegen ("Einpassen" wählt einen), ziehen, den Ansichtstitel festlegen, den Zuschnitt zurücksetzen.
4. Planblätter für alle Geschosse auf einmal - [[cmd:view.sheets_for_levels]]; Planblätter für eine Herausgabe gruppieren - [[cmd:view.sheet_set]].
5. Die Felder des Plankopfs und die Revisionen in den "Planblatteigenschaften" ausfüllen.
6. Drucken oder exportieren: [[topic:printing]].

## keys
- `SS` - neues Planblatt, `PV` - Ansicht platzieren
- `Del` - einen Planausschnitt vom Planblatt entfernen (die Ansicht bleibt im Projekt)

## tips
- Eine auf einem Planblatt platzierte Ansicht bleibt im Projektbrowser: Modelländerungen erscheinen sofort auf dem Planblatt.
- Der Ansichtsmaßstab steuert Linienstärken und Texthöhe: Auf dem Planblatt behalten sie ihre reale Papiergröße.
- Listen werden ebenfalls mit `PV` platziert.
- "Planblattliste platzieren" fügt eine Tabelle der Planblätter des Projekts hinzu, die sich selbst aktualisiert. Das Platzierungsfenster bietet außerdem Legenden für Materialien, Wandtypen und Linien.
- Eine lange Liste wird in Spalten mit wiederholter Kopfzeile geteilt; die Leiste über der gewählten Tabelle legt Spaltenhöhe und Abstand fest.
- Doppelklick auf eine Zelle des Plankopfs setzt ihren Wert für dieses Planblatt. Werte, die für alle Planblätter gelten, stammen aus [[cmd:mgr.project_info]].
- Langer Text in einer Liste wird innerhalb seiner Spalte umbrochen. Eine Liste wird innerhalb des Rahmens in Spalten geteilt. Passen die Zeilen dennoch nicht, nennt das Planblatt, wie viele nicht angezeigt werden, und die Symbolleiste sowie der Druckbericht warnen.
- Schnittmarken in Grundrissen zeigen Ansichtsnummer und Planblattnummer und aktualisieren sich bei der Neunummerierung von Planblättern.
