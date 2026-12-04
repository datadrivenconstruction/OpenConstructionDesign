# Sanitär: Rohre und Armaturen
@tags Sanitär, Wasser, Abwasser, Entwässerung, Rohr, Sanitärobjekt, Gefälle, plumbing, drain, pipe
@commands mep.fixture mep.pipe mep.fitting mep.connect mep.system mep.route mep.check_system
@see mep mep_equipment mep_systems clash

Trinkwasser-, Abwasser- und Entwässerungsleitungen entstehen aus Sanitärobjekten, Rohren und Formstücken, werden dann zu Systemen gruppiert und auf Unterbrechungen geprüft.

## steps
1. Platzieren Sie die Sanitärobjekte (Bodenabläufe, Warmwasserbereiter und die übrigen Objekte der Bibliothek) mit [[cmd:mep.fixture]]: Typ wählen, dann einen Punkt anklicken ([[topic:mep_equipment]]).
2. Verlegen Sie die Rohre mit `PI` ([[cmd:mep.pipe]]): Größe, Höhe und System in der Optionsleiste wählen, dann die Punkte anklicken. Ein Gefälle für Abwasserleitungen ergibt sich aus den Höhen der Punkte.
3. Schließen Sie Bögen und Größenwechsel mit [[cmd:mep.fitting]] ab und schließen Sie ein Rohr mit `CN` ([[cmd:mep.connect]]) an einen Anschluss eines Sanitärobjekts an.
4. Fassen Sie Rohre und Sanitärobjekte mit `SY` ([[cmd:mep.system]]) zu einem System zusammen oder verlegen Sie eine Trasse automatisch mit `RU` ([[cmd:mep.route]]).
5. Starten Sie die Verbindungsprüfung `CS` ([[cmd:mep.check_system]]): Sie findet offene Enden und isolierte Abschnitte. Beheben Sie sie und prüfen Sie erneut.
6. Prüfen Sie die Rohre gegen das Tragwerk: [[topic:clash]].

## keys
- `PI` - Rohr, `CN` - verbinden
- `SY` - System, `RU` - automatische Trasse, `CS` - Prüfung
- `Enter` - Strang beenden, `Esc` - beenden

## tips
- Ein Strang ist ein Datensatz: Wählen Sie ihn aus, um die Größe in den Eigenschaften zu ändern.
- Wasser- und Abwassersysteme haben im Projektbrowser eigene Gruppen; nutzen Sie sie in Listen und Sichtbarkeitsfiltern ([[topic:mep_systems]]).
- Die automatische Trasse umgeht Hindernisse, aber prüfen Sie die endgültige Geometrie im Grundriss und in 3D.
- Defekte Systeme erscheinen in der Warnungsliste ([[topic:warnings]]).
