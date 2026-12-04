# Phasen und Abbruch
@tags Phasen, Abbruch, Umbau, Bestand, Neubau
@context mgr.phases mod.demolish
@commands mgr.phases mod.demolish view.filters
@see visibility schedules

Phasen beschreiben den Lebenslauf eines Projekts: Bestand, Abbruch, Neubau. Jedes Element merkt sich die Phase seiner Erstellung und seines Abbruchs, und eine Ansicht zeigt eine gewählte Phase.

## steps
1. [[cmd:mgr.phases]] (`PH`) öffnen - das Fenster "Phasen": die Phasenreihenfolge (Doppelklick benennt um), die Schaltfläche "Aktuell" (die Phase neuer Elemente), eine Phase hinzufügen.
2. Unter "Ansichtsphase und Filter" die Phase und den Filter für den Grundriss festlegen: kein Filter, Phasenergebnis, Aufmaß (Bestand), Abbruch, Projekt, nur Neubau, alle Phasen; außerdem gibt es Grundriss-Voreinstellungen "Aufmaß", "Abbruch", "Projekt".
3. Neue Elemente erhalten die aktuelle Phase.
4. Abbruch: Elemente wählen und `DX` ([[cmd:mod.demolish]]) drücken - sie werden in der aktuellen Phase als abgebrochen markiert; das Fenster listet sie mit einer Wiederherstellungsoption auf.
5. Der Filter bestimmt, was angezeigt wird: Aufmaß zeigt den Bestand, Abbruch zeigt das Entfernte, Projekt zeigt das Ergebnis.
6. Die Listentabelle lässt sich nach Phase einschränken ([[topic:schedules]]).

## keys
- `PH` - Phasen, `DX` - abbrechen

## tips
- Der Abbruch löscht ein Element nicht: Es lässt sich wiederherstellen und in Abbruchkalkulationen erfassen.
