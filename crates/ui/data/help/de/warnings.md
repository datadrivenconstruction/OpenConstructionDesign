# Warnungen und Prüfungen
@tags Warnungen, Fehler, Prüfungen, Probleme, Status
@context view.warnings mgr.warnings panel.issues
@commands view.warnings mgr.warnings panel.issues data.check
@see checks_compare clash import_ifc

Der Editor überhäuft nicht mit modalen Dialogen: Probleme werden im Warnungsfenster gesammelt, und die Statusleiste zeigt die Summe - ✓, ⚠ N oder ✖ N.

## steps
1. Auf den Prüfzähler in der Statusleiste klicken oder [[cmd:view.warnings]] (`WG`) öffnen.
2. Die Liste ist nach Art gruppiert: nicht geschlossene Räume, verwaiste Bindungen, Importwarnungen usw.
3. Auf einen Eintrag klicken - das betroffene Element wird gewählt, und die Ansicht springt dorthin.
4. Die Ursache beheben; der Eintrag verschwindet nach der Neuberechnung.
5. Vor der Herausgabe sicherstellen, dass der Zähler leer ist oder die Anmerkungen beabsichtigt sind.

## keys
- `WG` - Warnungsfenster
- `Esc` - Fenster schließen

## tips
- Jede Meldung sagt, was geschehen ist, warum und was zu tun ist.
- Der Meldungsfeed der Befehlszeile zeigt aktuelle Ereignisse ("4 Wände erstellt, 3 Ecken verbunden").
- Warnungen beim IFC- und `.rvt`-Import: [[topic:import_ifc]].
