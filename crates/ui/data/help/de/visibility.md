# Sichtbarkeit und Ansichtsgrafik
@tags Sichtbarkeit, ausblenden, isolieren, Filter, Ansichtsvorlage, Grafik
@context mod.hide mod.isolate mod.reveal mod.apply_hide view.hide_cat view.filters view.template view.detail_level view.thin_lines
@commands mod.hide mod.isolate mod.reveal mod.apply_hide view.hide_cat view.filters view.template view.detail_level view.thin_lines
@see big_files section_box selection

Die Sichtbarkeit gilt je Ansicht: Elemente lassen sich vorübergehend ausblenden oder isolieren, eine Kategorie ausblenden, Filter einrichten und eine Ansichtsvorlage anwenden. Das Modell bleibt unberührt - nur das Sichtbare ändert sich.

## steps
1. Elemente wählen und `HH` ([[cmd:mod.hide]]) zum Ausblenden drücken oder `HI` ([[cmd:mod.isolate]]), um nur sie zu behalten.
2. Eine ganze Kategorie ausblenden: `HC` ([[cmd:view.hide_cat]]).
3. Alles zurückholen mit [[cmd:mod.reveal]] (`HR`). Beim Ausblenden oder Isolieren erhält die Ansicht einen Rahmen und ein Abzeichen; das Kreuz auf dem Abzeichen setzt ebenfalls zurück.
4. Um das Ausblenden für die Ansicht dauerhaft zu machen, es anwenden: [[cmd:mod.apply_hide]] (`HA`).
5. Regelbasierte Grafik ([[cmd:view.filters]]), Ansichtsvorlagen ([[cmd:view.template]]), Detaillierungsgrad ([[cmd:view.detail_level]]) und dünne Linien ([[cmd:view.thin_lines]]).

## keys
- `HH` - ausblenden, `HI` - isolieren, `HR` - einblenden
- `HA` - auf Ansicht anwenden

## tips
- Ausblenden und Isolieren funktionieren in Grundriss, Schnitt, Ansicht und 3D; eine Tür oder ein Fenster ist nur zusammen mit seinem Host sichtbar.
- Isolieren ist das wichtigste Werkzeug für große Modelle: [[topic:big_files]].
- Ausgeblendete Elemente erscheinen weiterhin in Listen und Exporten - sie werden nicht gelöscht.
