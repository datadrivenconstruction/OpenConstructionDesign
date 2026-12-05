# Parameter
@tags Parameter, Eigenschaften, Projektparameter, Felder
@context mgr.params mgr.project_params
@commands mgr.params mgr.project_params mgr.types
@see families query_bulk schedules

Parameter enthalten Elementdaten: Maße, Materialien, Kennzeichen. Familienparameter gehören zum Typ; Projektparameter fügen vielen Kategorien gleichzeitig gemeinsame Felder hinzu.

## steps
1. Ein Element wählen - der Eigenschaftenbereich zeigt seine Parameter, getrennt nach Instanz und Typ.
2. Typparameter werden im Fenster [[cmd:mgr.params]] (`PA`) bearbeitet: Die Änderung gilt für jedes Element des Typs.
3. Ein gemeinsamer Parameter für Kategorien (z. B. "Feuerwiderstand"): [[cmd:mgr.project_params]] (`PJ`) - Name, Datentyp, Kategorien.
4. Ein neuer Parameter steht sofort in Listen, Filtern und Abfragen zur Verfügung.
5. Werte in den Eigenschaften, in einer Liste oder gesammelt über `.xlsx` eintragen ([[topic:xlsx_sync]]).
6. Für Bedingungen und Massenänderungen [[topic:query_bulk]] verwenden.

## keys
- `PA` - Familienparameter, `PJ` - Projektparameter
- `Ctrl+Z` - rückgängig

## tips
- Den Datentyp (Zahl, Länge, Text, Ja/Nein) vorab wählen: Eine spätere Änderung ist aufwendiger.
- Eine Typänderung ist eine einzelne Rückgängig-Operation.
