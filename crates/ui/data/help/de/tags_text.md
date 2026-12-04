# Beschriftungen, Text, Hinweislinien, Nummerierung
@tags Beschriftung, Text, Hinweislinie, Nummerierung, Annotation
@context ann.tag ann.tag_all ann.text ann.number ann.leader
@commands ann.tag ann.tag_all ann.text ann.number ann.leader
@see dimensions rooms_areas schedules

Annotationen beschriften Elemente in einer Ansicht: Eine Beschriftung liest Elementparameter (Typ, Nummer, Fläche), Text wird von Hand eingegeben, eine Hinweislinie zeigt auf ein Element.

## steps
1. Ein Element beschriften: `TG` ([[cmd:ann.tag]]) - eine Tür, ein Fenster, eine Wand oder einen Raum anklicken; eine Beschriftung lässt sich am Kopf ziehen, `Delete` entfernt sie.
2. Alle beschriften: `TA` ([[cmd:ann.tag_all]]) - die Kategorien wählen; der Dialog zeigt, wie viele Beschriftungen hinzugefügt werden.
3. Nummerierung: `NU` ([[cmd:ann.number]]) - jeder Klick setzt die nächste Nummer (+1) auf das Element; ein Klick ist ein Rückgängig-Schritt.
4. Freier Text (`TX`, [[cmd:ann.text]]) und Hinweislinien (`LD`, [[cmd:ann.leader]]): die Position anklicken, mehrere Zeilen direkt in der Ansicht eingeben; `Ctrl+Enter` oder ein Klick außerhalb des Rahmens übernimmt. Ein zweiter Klick auf den gewählten Text öffnet die Bearbeitung erneut.
5. Der Text einer Beschriftung stammt aus Parametern - sie in den Eigenschaften ändern, und die Beschriftung aktualisiert sich.

## keys
- `TG` beschriften, `TA` alle beschriften, `NU` Nummerierung
- `Delete` - Beschriftung unter dem Cursor entfernen, `Esc` - beenden

## tips
- Eine Beschriftung mit leerer Nummer zeigt "?".
- Beschriftungen gehören zu einer Ansicht: In einem anderen Grundriss müssen sie gesondert platziert werden.
