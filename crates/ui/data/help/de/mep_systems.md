# Systeme, Auto-Trassierung, Prüfungen
@tags System, Auto-Trassierung, Konnektivität, Prüfung
@context mep.system mep.route mep.check_system
@commands mep.system mep.route mep.check_system mep.connect view.services_3d
@see mep mep_equipment clash

Ein System fasst Ausstattung und Trassen eines Zwecks zusammen (Lüftung, Heizung, Wasser). Die Auto-Trassierung legt eine Trasse zwischen zwei Punkten, und die Prüfung findet Unterbrechungen.

## steps
1. Ausstattung und Trassen wählen und `SY` ([[cmd:mep.system]]) drücken - ein System wird erzeugt; Name und Typ festlegen.
2. Eine Trasse automatisch legen: `RU` ([[cmd:mep.route]]) - Start- und Endpunkte oder Anschlüsse wählen.
3. Das Ergebnis in Grundriss und 3D prüfen; bei Bedarf mit Griffen anpassen.
4. `CS` ([[cmd:mep.check_system]]) - Konnektivitätsprüfung: findet nicht angeschlossene Enden und isolierte Segmente.
5. Die Probleme beheben (`CN`, [[cmd:mep.connect]]) und erneut prüfen.
6. Eine Kollisionsprüfung gegen das Tragwerk ausführen: [[topic:clash]].

## keys
- `SY` - System, `RU` - Auto-Trassierung, `CS` - Prüfung
- `CN` - verbinden
- `Esc` - beenden

## tips
- [[cmd:view.services_3d]] zeigt die Systeme in ihren Farben, das Gebäude darum als blassen Schatten, auf Wunsch geschossweise; dieselbe Schaltfläche steht im Systembrowser.
- Die Auto-Trassierung umgeht Hindernisse, die endgültige Geometrie sollte aber geprüft werden.
- Systeme lassen sich in Listen und Sichtbarkeitsfiltern verwenden.
- Unterbrochene Systeme erscheinen in der Warnungsliste ([[topic:warnings]]).
