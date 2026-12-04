# Geschosse
@tags Geschoss, Etage, Geschosshöhe, Höhenkote, Höhe
@context mgr.level arch.level str.level mgr.level_rename mgr.level_delete view.level_up view.level_down view.underlay
@commands mgr.level arch.level mgr.level_rename mgr.level_delete view.level_up view.level_down view.underlay view.plan
@see grids walls navigation_2d

Geschosse legen Höhen fest: Wände, Decken und Grundrisse sind an sie gebunden. Ein Grundriss gehört immer zu einem Geschoss, und neue Elemente werden darin gezeichnet.

## steps
1. Geschosse wechseln und ihre Höhenkoten im Projektbrowser oder in einem Schnitt / einer Ansicht ansehen ([[topic:sections_elevations]]).
2. [[cmd:mgr.level]] (`LV`) ausführen: Der Dialog "Neues Geschoss" fragt nach einem Namen und einer Höhenkote in Metern (zum Beispiel `3,000`); das Geschoss wird erzeugt und aktiviert.
3. Ein Grundriss gehört immer zum aktiven Geschoss; [[cmd:view.plan]] kehrt zum Grundriss zurück.
4. [[cmd:mgr.level_rename]] (`LR`) öffnet den Dialog "Geschoss" für das aktuelle Geschoss (Name und Höhenkote); [[cmd:mgr.level_delete]] (`LX`) löscht das aktuelle Geschoss.
5. Geschosse mit `Ctrl+PageUp` / `Ctrl+PageDown` wechseln.
6. Um Wände auszurichten, die Unterlage des darunterliegenden Geschosses einschalten - `UL` ([[cmd:view.underlay]]).

## keys
- `LV` - neues Geschoss
- `LR` - umbenennen / Höhenkote ändern, `LX` - löschen
- `Ctrl+PageUp` / `Ctrl+PageDown` - Geschoss nach oben / unten
- `UL` - Unterlage des darunterliegenden Geschosses

## tips
- An ein Geschoss gebundene Wände folgen seiner Höhenkote; die Wandoberkante kann an das darüberliegende Geschoss gebunden werden ([[topic:wall_profile]]).
- Geschossmarken und Ausdehnungen gelten je Ansicht und lassen sich in einem Schnitt mit Griffen ziehen.
