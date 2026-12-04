# Skripte und Aktionsaufzeichnung
@tags Skript, Automatisierung, Makro, Knoten, aufzeichnen
@context mgr.scripts mgr.record
@commands mgr.scripts mgr.record data.query
@see query_bulk command_palette

Ein Skript ist eine Bearbeitungsdatei: ein JSON-Umschlag in der Bearbeitungssprache, die die Werkzeuge, der XLSX-Import und der Assistent verwenden. Es hat einen Titel und Gruppen von Operationen (erstellen, ändern, löschen). Skripte liegen im Skriptordner des Einstellungsverzeichnisses; das Fenster zeigt den Ordnerpfad.

## steps
1. `SR` ([[cmd:mgr.scripts]]) drücken - die Skripte des Ordners werden nach Namen aufgelistet.
2. Um eines hinzuzufügen, "Skript hinzufügen" drücken und eine `.json`-Datei wählen: Sie wird geprüft und in den Ordner kopiert (ein vorhandenes Skript wird nie überschrieben).
3. Ein Skript wählen: Sein Titel und seine Gruppen mit der Anzahl der Operationen werden angezeigt; eine nicht lesbare Datei nennt den Grund.
4. "Vorschau" ist ein Probelauf an einer Kopie des Modells: wie viele Elemente das Skript erstellen, ändern und löschen würde. Das Modell bleibt unberührt.
5. "Ausführen" wendet das Skript an; wird eine Operation abgelehnt, ändert sich nichts, und der Grund wird angezeigt.
6. Massenänderungen nach Bedingung gehen einfacher mit einer Abfrage: [[topic:query_bulk]].

## keys
- `SR` - Skripte
- `Ctrl+Z` - den letzten Skriptlauf rückgängig machen
- `Ctrl+K` - Palette

## tips
- Ein Skriptlauf ist ein Verlaufseintrag; `Ctrl+Z` macht ihn vollständig rückgängig.
- Der Änderungsverlauf nennt das Skript als Urheber seiner Änderungen.
- Unbekannte Felder und Umschläge einer neueren Version werden abgelehnt, sodass ein Tippfehler nie ein halbes Skript ausführt.
