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
- Im Erdreich wird ein Kabel in trockenem Boden in 0,7 m Tiefe gerechnet, und die Temperatur ist die des Bodens.
- Eine Kabelrinne wird als geschlossene Rinne gerechnet, was die kleineren, sichereren Ströme ergibt.
- Eine Gerätelast lässt sich je Anschluss setzen; „Familienwert“ stellt den Wert der Familie wieder her.
- Die Kabelströme berechnet das eigene Wärmemodell des Programms, abgerundet. Eine Elektrofachkraft muss sie bestätigen; sie sind kein Nachweis nach IEC oder DIN. Eigene Werte lassen sich unter Länderregeln, Werte aus kostenpflichtigen Normen eintragen und ersetzen dann das Modell. Nicht erfasst: Rohre in Wärmedämmung, direkte Sonne und Oberschwingungen; dort trägt das Kabel weniger.
- Erzeugte Stromkreise sind für die Stromkreise bemessen, die mit ihnen Wanne oder Rohr teilen oder dicht daneben laufen; die Querschnitte können daher größer sein als bei einzeln verlegtem Kabel. Jeder Stromkreis gilt mit dem Nennstrom seines Schutzschalters, die Nachbarn mit ihrem Betriebsstrom und der Wärme ihres eigenen Querschnitts; im Projekt hinterlegte Häufungsfaktoren zählen stattdessen die Stromkreise. Erfasst werden nur verlegte Kabel; für andere "Stromkreise in der Gruppe" eintragen. Das Ergebnis muss eine Elektrofachkraft bestätigen.
