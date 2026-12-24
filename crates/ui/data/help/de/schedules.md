# Listen und Tabellen
@tags Liste, Tabelle, Mengen, Mengenermittlung, Aufstellung
@context view.schedule data.table
@commands view.schedule data.table data.export_xlsx data.query
@see xlsx_sync query_bulk sheets

Eine Liste ist eine lebendige Datenansicht des Modells: Zeilen sind Elemente der gewählten Kategorie, Spalten sind Parameter. Sie aktualisiert sich bei jeder Modelländerung und ist mit der Auswahl im Grundriss und in 3D synchronisiert.

## steps
1. Die Oberfläche "Modell + Tabelle" öffnen (`Ctrl+Alt+5`, [[topic:workspaces]]): Die Listentabelle liegt neben dem Modell.
2. Spalten wählen (Menü "Spalten"), Zeilen filtern ("Filter": Text ist eine Teilzeichenfolge; Zahlen `>5`, `<=3000`, `=2,5`, `<>0`; `!` negiert), gruppieren und Zwischensummen bilden ("Gruppen"). Summen werden automatisch berechnet.
3. Berechnete Spalten: das Menü "Formeln" - eine Spalte ist ein Ausdruck wie `[Length] * [Height]`, `round(x; 2)`, `if(a > b, 1, 0)`.
4. Auf eine Zeile klicken - das Element wird in den Ansichten hervorgehoben; die Auswahl funktioniert auch umgekehrt.
5. Für Massenänderungen die Tabelle über das Tabellenmenü ".xlsx-Export" exportieren und mit einer Vorschau zurückkehren: [[topic:xlsx_sync]].
6. Zeilen lassen sich auch nach Phase einschränken (Filter "Phase": alle, in einer Phase gebaut, Abbruchliste) - [[topic:phases]].

## keys
- `Ctrl+Alt+5` - Oberfläche "Modell + Tabelle"

## tips
- Jeder Bauteilplan nennt seinen Umfang: das ganze Gebäude (Voreinstellung), eine Ebene oder mehrere. «Umfang» über der Tabelle wählt ihn; ein auf dem Blatt ausgewählter Plan hat dieselbe Wahl, und XLSX-, CSV- und PDF-Dateien nennen ihn. Ein früher platzierter Plan behält die gezeigten Ebenen.
- Mengen stammen aus der realen Geometrie: Schichten, Öffnungen und Schnitte werden berücksichtigt.
- Wandspalten umfassen Länge, Höhe, Dicke, Grundrissfläche und Seitenfläche.
- Bedingungen nötig ("Türen breiter als 900")? Eine Abfrage verwenden: [[topic:query_bulk]].
