# Wandschichten und Wandbearbeitung
@tags Schichten, Wandaufbau, Dicke, Material, zusammengesetzte Wand, Wandbearbeitung
@context mod.wall_edit
@commands mod.wall_edit mgr.types mgr.materials mod.change_type
@see walls wall_joins wall_profile families

Ein Wandtyp besteht aus Schichten (Mauerwerk, Dämmung, Putz, ...), jede mit eigener Dicke und eigenem Material. [[cmd:mod.wall_edit]] öffnet den Bearbeitungsbereich für die gewählte Wand: Schichten, Verbindungen, vertikaler Aufbau, Öffnungen.

## steps
1. Eine Wand wählen und [[cmd:mod.wall_edit]] ausführen.
2. Auf der Registerkarte der Schichten Schichten hinzufügen, entfernen oder umordnen; Dicke und Material festlegen.
3. Die Schichtpriorität entscheidet, wie Verbindungen bereinigt werden: Eine Schicht höherer Priorität "schneidet durch" die anderen.
4. Bei zusammengesetzten Wänden die Wand der Höhe nach in Teile mit unterschiedlichem Aufbau teilen (vertikaler Aufbau); Schichten können an Enden und in Öffnungen umlaufen.
5. Änderungen am Typ vornehmen ([[cmd:mgr.types]], `TY`), um jede Wand dieses Typs zu ändern; den Typ der Auswahl mit [[cmd:mod.change_type]] (`CY`) ändern.
6. Das Ergebnis in einem Schnitt oder in 3D prüfen: Verbindungen und Öffnungen werden automatisch neu berechnet.

## keys
- `TY` - Typenverwaltung
- `CY` - Typ der Auswahl ändern
- `Esc` - Bereich schließen, ohne einen unfertigen Schritt anzuwenden
- `Ctrl+Z` - Bearbeitung rückgängig

## tips
- Eine Typänderung ist eine einzelne Operation: Ein `Ctrl+Z` stellt alles wieder her.
- Verschwindet eine Schicht an einer Verbindung, die Schichtprioritäten prüfen.
