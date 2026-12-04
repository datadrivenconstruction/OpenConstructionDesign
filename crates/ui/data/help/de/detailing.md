# 2D-Detaillierung
@tags Detail, Schraffur, Füllbereich, Revisionswolke, Legende, Detaillinie
@context ann.detail ann.region ann.detail_line ann.cloud ann.legend
@commands ann.detail ann.region ann.detail_line ann.cloud ann.legend
@see tags_text dimensions sheets

2D-Elemente existieren nur in einer Ansicht und sind nicht Teil des Modells: Details, Linien, Füllbereiche, Revisionswolken und Legenden.

## steps
1. Detaillinie: `DL` ([[cmd:ann.detail_line]]) - Segmente über die Ansicht.
2. Schraffur und Füllung: `FG` ([[cmd:ann.region]]) - eine geschlossene Kontur zeichnen und ein Muster wählen.
3. Bibliotheksdetail: `DC` ([[cmd:ann.detail]]) - ein fertiges Detail einfügen.
4. Revisionswolke: `RC` ([[cmd:ann.cloud]]) - den geänderten Bereich umkreisen.
5. Legende: `LG` ([[cmd:ann.legend]]) - eine Symbolerklärung für ein Planblatt.
6. Die Ansicht auf einem Planblatt platzieren ([[topic:sheets]]) - 2D-Elemente gelangen in den Druck.

## keys
- `DL` `FG` `DC` `RC` `LG`
- `Enter` - Kontur abschließen
- `C` - Linie schließen
- `Backspace` - letzten Punkt entfernen
- `Esc` - beenden

## tips
- 2D-Elemente gehören zur Ansicht, nicht zum Modell: In anderen Grundrissen fehlen sie.
- Wolken direkt vor der Herausgabe von Planblättern mit Änderungen platzieren.
- Linien und Bereiche werden mit der normalen Auswahl und `Del` entfernt.
