# Elektro: Geräte und Stromkreise
@tags Elektro, Stromkreis, Verteiler, Sicherung, Kabel, Spannungsfall, Last, Strombelastbarkeit, electrical, circuit
@context mep.circuits
@commands mep.circuits mep.device mep.light mep.tray mep.conduit mep.connect
@see mep mep_equipment mep_systems

Elektrogeräte und Leuchten werden wie Komponenten platziert und haben Anschlüsse; Kabelrinnen und Leerrohre tragen die Trassen. Der Stromkreis-Editor listet die Stromkreise jedes Verteilers mit Lasten, Kabelquerschnitten und Regelprüfungen auf.

## steps
1. Geräte und Leuchten platzieren: [[cmd:mep.device]], [[cmd:mep.light]] ([[topic:mep_equipment]]).
2. Kabelrinnen und Leerrohre verlegen: [[cmd:mep.tray]], [[cmd:mep.conduit]] ([[topic:mep]]). Eine Trasse schließen Sie mit `CN` ([[cmd:mep.connect]]) an einen Geräteanschluss an.
3. Legen Sie die Stromkreise an einem Verteiler an und öffnen Sie dann [[cmd:mep.circuits]] („Stromkreise“).
4. Stellen Sie je Stromkreis Art (Kraft oder Beleuchtung), Pole, Spannung, Leiter (Kupfer oder Aluminium), Lastart, Leistungsfaktor, Verlegeart, Umgebungstemperatur, Anzahl der Stromkreise in der Gruppe, Sicherung, Kabelquerschnitt und Spannungsfall-Grenze ein.
5. „Auto-Dimensionierung“ wählt den Kabelquerschnitt. Passt keiner, meldet sie das: den Stromkreis aufteilen.
6. Lesen Sie die Regelprüfung: Laststrom gegen Sicherung (EL-BRK-01), Sicherung gegen die abgeminderte Strombelastbarkeit des Kabels (EL-BRK-02), Normwert der Sicherung (EL-BRK-03), Mindestquerschnitt (EL-CAB-01) und Spannungsfall (EL-DRP-01). Dann Anwenden oder Zurücksetzen.

## keys
- `CN` - eine Trasse an einen Anschluss anschließen
- `Esc` - Befehl beenden

## tips
- Drei Pole nehmen die Außenleiterspannung 400 V. Der Leistungsfaktor liegt über 0 und höchstens bei 1, die Temperatur bei -40..100 C.
- Im Erdreich verlegt, wird ein Kabel nach IEC 60364-5-52 Methode D2 gerechnet, und die Temperatur ist die des Bodens. Für drei Phasen im Erdreich gibt es keine geprüften Werte: Wählen Sie eine andere Verlegeart oder teilen Sie den Stromkreis.
- Eine Kabelrinne wird als geschlossene Rinne gerechnet (Methode C), was die kleineren, sichereren Ströme ergibt.
- Eine Gerätelast lässt sich je Anschluss setzen; „Familienwert“ stellt den Wert der Familie wieder her.
- Die Stromtabellen und Abminderungsfaktoren der IEC 60364-5-52 werden nicht mitgeliefert, weil die Norm verkauft wird. Tragen Sie sie einmal aus Ihrem Exemplar unter Länderregeln, Werte aus kostenpflichtigen Normen ein oder laden Sie eine Bürodatei; bis dahin nennt die Prüfung die fehlende Tabelle.
