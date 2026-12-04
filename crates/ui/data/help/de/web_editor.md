# Editor im Browser
@tags Browser, Web, WebAssembly, WebGL, nur Ansicht, ERP, browser, view only
@see erp_link files_projects cli_mcp

Der Editor läuft auch in einem Browser-Tab. Es ist dasselbe Programm wie auf dem Desktop; Modell, Änderungsprotokoll, Prüfungen, Generatoren sowie IFC-Import und -Export funktionieren genauso.

## steps
1. Öffnen Sie den Editor im Bereich Design des ERP ([[topic:erp_link]]) oder auf der Seite, die ihn einbindet. Es muss nichts installiert werden.
2. Arbeiten Sie wie auf dem Desktop. Das `.ddc`-Projekt ist dieselbe Datei und liegt im Speicher der Seite.
3. Kopieren und Einfügen funktionieren innerhalb des Editors; die Zwischenablage des Systems wird nicht verwendet.
4. Auf Touch-Geräten und kleinen Bildschirmen öffnet der Editor nur zur Ansicht. Mit `?edit` oder `?view` in der Adresse erzwingen Sie Bearbeiten oder nur Ansicht.
5. Lange Vorgänge laufen in einem Zug, denn eine Seite hat keine Threads: Warten Sie, bis sie enden.

## keys
- `?empty` - ohne das Beispielhaus starten
- `?webgpu` - mit WebGPU zeichnen, wo der Browser es hat (sonst WebGL2)
- `?view` und `?edit` - nur Ansicht oder Bearbeiten erzwingen

## tips
- Nicht im Browser: Lua-Skripte, die Dateidialoge und Dateizuordnungen des Systems, der Autosave-Ordner und die Absturzwiederherstellung, die Update-Prüfung, die Konverter für geschlossene Formate und die lokalen KI-Schlüssel.
- KI-Anfragen laufen über die Host-Seite, die Schlüssel erreichen also nie den Browser. Es gibt hier weder MCP-Server noch Befehlszeile ([[topic:cli_mcp]]).
- Im Modus nur Ansicht verweigert die Datenbank selbst jeden Schreibzugriff.
