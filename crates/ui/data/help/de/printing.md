# Drucken und PDF
@tags drucken, PDF, SVG, Plansatz, Plot
@context view.print_sheets data.export_pdf
@commands view.print_sheets data.export_pdf view.sheet_set
@see sheets export

Planblätter werden als Vektor-PDF-Dateien (optional auch DXF) ausgegeben: Linien bleiben Linien, Text bleibt Text, und die Linienstärken folgen den Einstellungen. SVG-Dateien können ebenfalls geschrieben werden. Der Editor hat keine Druckerausgabe: die PDF drucken.

## steps
1. Planblätter vorbereiten ([[topic:sheets]]) und bei Bedarf einen Satz: [[cmd:view.sheet_set]].
2. Das Fenster "Planblätter drucken" öffnen: [[cmd:view.print_sheets]] oder die Schaltfläche "Drucken..." auf einem Planblatt; den Bereich wählen - aktuelles Planblatt, alle, ausgewählte oder ein Satz.
3. `XP` ([[cmd:data.export_pdf]]) öffnet dasselbe Fenster.
4. Papier ("wie auf dem Planblatt" oder ein Format, Hoch- / Querformat) und Ausgabe festlegen: eine PDF mit einer Seite je Planblatt oder eine PDF je Planblatt, optional zusätzlich eine DXF je Planblatt; den Dateinamen festlegen.
5. Die Ausgabe starten; das Fenster meldet die Anzahl der geschriebenen Planblätter.
6. Das Ergebnis aus dem Ordner öffnen und das erste Planblatt prüfen.

## keys
- `XP` - PDF/SVG exportieren

## tips
- Ein Plansatz lässt sich beliebig oft drucken - eine ganze Herausgabe in einer Aktion.
- Papierformate A0-A4 und ANSI A-E werden unterstützt.
- Zur Übergabe des Modells (nicht der Zeichnungen) [[topic:export]] verwenden.
- Das Druckfenster zeigt rechts eine Vorschau jeder Seite. Das PDF-Kästchen abwählen, um nur DXF auszugeben.
- Der Druck läuft im Hintergrund mit Fortschrittsbalken und Stopp-Schaltfläche. Ein fehlgeschlagenes Planblatt stoppt den Satz nicht: Der Bericht nennt es mit dem Grund. Vor dem Drucken in einen Ordner listet das Fenster die Dateien auf, die ersetzt werden, und bittet um Bestätigung.
