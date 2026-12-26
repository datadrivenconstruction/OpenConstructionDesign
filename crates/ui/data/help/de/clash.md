# Kollisionsprüfung
@tags Kollision, Durchdringung, Konflikt, Bericht, Clash
@context data.clash data.clash_report data.coordination
@commands data.clash data.clash_report data.coordination mod.isolate view.section_box
@see mep structure checks_compare

Die Kollisionsprüfung findet Durchdringungen zwischen zwei Elementmengen (z. B. Lüftungskanäle und Träger) anhand der tatsächlichen Geometrie und erstellt einen Bericht.

## steps
1. `CH` ([[cmd:data.clash]]) ausführen.
2. Mengen A und B festlegen: Kategorien (Lüftungskanäle, Rohre, Kabelrinnen, Leerrohre, Wände, Decken, Stützen, Träger), ein Geschoss oder alle Geschosse, oder nur die Auswahl. Den Modus "Hart" oder "Abstand" wählen und eine Toleranz in mm festlegen.
3. "Prüfen" drücken. Gefundene Paare werden mit Status, Elementen, Geschoss, Volumen und Lage aufgelistet; "Anzeigen" hebt ein Paar in den Ansichten hervor.
4. "Anzeigen" isoliert das Paar; "Isolierung zurücksetzen" stellt die Ansicht wieder her. Auch eine Schnittbox (`BX`) hilft, die Stelle zu untersuchen.
5. Einem Paar einen Status (neu, aktiv, geprüft, gelöst, genehmigt) und einen Kommentar geben oder eine Korrektur anwenden: Umleitung oberhalb, Umleitung unterhalb, Hülse / Öffnung (ein `Ctrl+Z` macht sie rückgängig). Dann "Erneut prüfen".
6. Das Ergebnis exportieren: [[cmd:data.clash_report]] - XLSX oder HTML.

## keys
- `CH` - Kollisionsprüfung

## tips
- Mit engen Paarungen beginnen (Rohre gegen Decken), nicht mit dem ganzen Modell: schneller und übersichtlicher.
- Importwarnungen und Kollisionen sind verschiedene Dinge: siehe [[topic:warnings]].
- Der Bericht lässt sich gut an Aufgabenmeldungen anhängen; die Zusammenfassungszeile zeigt neue, bestehende und gelöste Paare.
