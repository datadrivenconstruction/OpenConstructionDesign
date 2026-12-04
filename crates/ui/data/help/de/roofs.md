# Dächer
@tags Dach, Neigung, Giebel, Gaube, Extrusion
@context arch.roof arch.roof_extrusion arch.dormer arch.roof_opening
@commands arch.roof arch.roof_extrusion arch.dormer arch.roof_opening mass.roof_by_face
@see wall_profile openings_shafts ceilings

Ein Dach wird aus einem Grundriss (Flächen mit gegebener Neigung und Giebel) oder durch Extrusion eines Profils entlang einer Achse erzeugt. Gauben und Dachöffnungen schneiden das Dach nach einer Skizze aus.

## steps
1. Dach über Grundfläche: `RF` ([[cmd:arch.roof]]) - die Konturpunkte im Grundriss anklicken; `Enter` oder ein Klick auf den ersten Punkt schließt ab.
2. Jede Kante hat die Markierung "bestimmt die Neigung": `Space` schaltet sie für die letzte Kante um (eine Giebelkante hat keine Neigung). Der Neigungswinkel steht in der Optionsleiste.
3. Dach durch Extrusion: eine gerade Wand wählen und `RX` ([[cmd:arch.roof_extrusion]]) ausführen - über der Wand entsteht ein Giebelprofil mit 30 Grad, so tief wie die entfernteste parallele Wand.
4. Gaube: [[cmd:arch.dormer]] - die Öffnungskontur auf der Dachfläche.
5. Dachöffnung: [[cmd:arch.roof_opening]] - Kontur punktweise.
6. Die Wandoberkanten mit "Oberkante anbinden" ans Dach anbinden ([[topic:wall_profile]]).
7. Form des gewählten Dachs: [[cmd:arch.roof_gable]], [[cmd:arch.roof_hip]], [[cmd:arch.roof_mansard]]; Verbinden: [[cmd:arch.roof_join]]; Kanten: Stirnbrett [[cmd:arch.fascia]], Dachrinne [[cmd:arch.gutter]], Dachfenster [[cmd:arch.skylight]].

## keys
- `RF` - Dach über Grundfläche, `RX` - durch Extrusion
- `Enter` - Kontur abschließen
- `Space` - "bestimmt die Neigung" an der letzten Kante umschalten
- `Esc` - beenden

## tips
- Ein Dach auf einer Baukörperfläche: [[cmd:mass.roof_by_face]] ([[topic:mass_by_face]]).
- Der Neigungswinkel wird vor dem Abschließen des Dachs in der Optionsleiste festgelegt.
