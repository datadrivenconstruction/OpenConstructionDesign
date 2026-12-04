# TGA: Leitungstrassen
@tags Lüftungskanal, Rohr, Kabelrinne, Leerrohr, Formteil, TGA
@context mep.duct mep.pipe mep.tray mep.conduit mep.fitting ctx.mep.fitting mep.connect sel:mep
@commands mep.duct mep.pipe mep.tray mep.conduit mep.fitting mep.connect ctx.mep.fitting
@see mep_equipment mep_systems clash

Trassen sind Lüftungskanäle, Rohre, Kabelrinnen und Leerrohre. Sie werden in 3D aus Punkten mit Höhenangaben aufgebaut; Verbindungen und Bögen werden mit Formteilen vervollständigt.

## steps
1. Kanal `DT` ([[cmd:mep.duct]]), Rohr `PI` ([[cmd:mep.pipe]]), Kabelrinne `CT` ([[cmd:mep.tray]]).
2. In der Optionsleiste Größe, Höhenlage und System wählen; die Trassenpunkte anklicken.
3. `Enter` schließt die Trasse als einen Datensatz ab; Formteile an Bögen ergänzt das Modell.
4. Leerrohr, manuelle Formteile und Anschluss einer Trasse an Ausstattung: [[cmd:mep.conduit]], [[cmd:mep.fitting]], [[cmd:mep.connect]].
5. Größen werden in den Eigenschaften geändert.
6. Gruppierung zu einem System und Konnektivitätsprüfung: [[topic:mep_systems]].

## keys
- `DT` Kanal, `PI` Rohr, `CT` Kabelrinne
- `Enter` - abschließen, `Esc` - beenden

## tips
- An einem gewählten Strang setzt [[cmd:ctx.mep.fitting]] ("Formteil einfügen") einen Übergang auf eine andere Größe in einem Abstand vom Strangbeginn oder eine Kappe an einem offenen Ende. Das Netz prüft, ob das Formteil passt; ein Rückgängig-Schritt.
- Durchdringungen mit dem Tragwerk prüfen: [[topic:clash]].
- Trassen werden im Grundriss und in 3D angezeigt.
- Ausstattung und Endgeräte: [[topic:mep_equipment]].
