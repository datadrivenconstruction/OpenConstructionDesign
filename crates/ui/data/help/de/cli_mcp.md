# Befehlszeile und KI-Agenten (MCP)
@tags Befehlszeile, CLI, ddc, Stapel, MCP, KI-Agent, Token, Terminal, command line, batch
@context ai.mcp_settings
@commands ai.mcp_settings ai.mcp_confirm ai.mcp_revoke
@see ai_assistant export scripts files_projects

Das Programm `ddc` bearbeitet Modelldateien ohne Fenster, und der MCP-Server lässt einen KI-Agenten auf diesem Computer die Werkzeuge des Assistenten in Entwürfen Ihres Modells nutzen.

## steps
1. In einem Terminal gibt `ddc info <Datei>` die Elementzahlen nach Kategorie, die Geschosse und die Importwarnungen aus.
2. `ddc open <Datei> --export xlsx <Ziel>` schreibt Exporte (ifc, xlsx, csv, stl, obj, step, 3mf, svg und mehr). Die Eingabedatei wird nie überschrieben, und eine vorhandene Ausgabe bleibt erhalten, außer Sie geben `--force` an.
3. `ddc batch jobs.json` führt eine Liste unabhängiger Aufträge aus; ein fehlgeschlagener Auftrag stoppt die anderen nicht. `ddc tool list` zeigt die Werkzeuge des Assistenten, und `ddc tool <Name>` führt eines auf einer Kopie des Projekts aus ([[topic:ai_assistant]]).
4. Damit ein KI-Agent sich verbinden kann, öffnen Sie [[cmd:ai.mcp_settings]] („KI-Agenten verbinden“), schalten „KI-Agenten verbinden lassen“ ein und wählen einen Port (1024-65535).
5. Kopieren Sie das Token oder „KI-Agent-Konfiguration kopieren“ in den Agenten. Das Token wird nur einmal angezeigt.
6. Der Agent arbeitet in Entwürfen: Jeder Stapel wird zuerst geprüft, ist ein Rückgängig-Schritt, und das Modell ändert sich erst, wenn Sie Anwenden drücken. Nur Programme auf diesem Computer können sich verbinden.

## keys
- `--json` - ein JSON-Dokument auf stdout; `--quiet` - keine Fortschrittszeilen
- `--force` - eine vorhandene Ausgabedatei ersetzen
- Exit-Codes: 0 alles erledigt, 1 teilweise erledigt, 2 nichts erledigt oder falsche Argumente

## tips
- „Neues Token“ trennt die verbundenen Agenten sofort; [[cmd:ai.mcp_revoke]] entfernt den Zugriff.
- Mit [[cmd:ai.mcp_confirm]] warten die Pläne der KI-Agenten im Bereich auf Ihre Bestätigung. „In Entwürfen ohne Nachfrage anwenden“ lässt eine falsche Änderung durch, bevor Sie sie sehen, und endet mit der Sitzung.
- `ddc ai "<Anfrage>" --profile <Name>` führt den Assistenten ohne Fenster aus. Der Schlüssel kommt aus `DDC_AI_KEY` oder dem Schlüsselspeicher des Systems.
- Eine kurze Werkzeugliste kostet den Agenten weniger Tokens: Die Adresse `/mcp?tools=core` (oder `ddc mcp stdio --core`) listet zehn Werkzeuge; `find_tools`, `read_tool` und `use_tool` erreichen alle anderen, `docs_lookup` durchsucht die Modellierungsleitfäden.
- Verbindet sich ein Agent nicht, klicken Sie in [[cmd:ai.mcp_settings]] auf "Verbindung prüfen" oder starten Sie `ddc mcp check`: Der Test prüft Server, Token, Handshake und einen Aufruf über das Fenster und sagt, was zu tun ist. Ein Agent, der Programme startet, kann den Befehl `ddc mcp stdio` nutzen; er liest das aktuelle Token selbst.
- `ddc render <Datei>` schreibt ein PNG des Modells ohne Fenster (`--plan <Ebene>` für einen Grundriss). In Etappen arbeiten: schreiben, prüfen, rendern, das Bild ansehen, korrigieren.
- Der Browser-Editor hat weder MCP-Server noch Befehlszeile ([[topic:web_editor]]).
