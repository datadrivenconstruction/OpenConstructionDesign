# Elemente nach Formfläche
@tags nach Fläche, Baukörpergeschosse, Wand nach Fläche, Decke nach Fläche
@context mass.wall_by_face mass.curtain_by_face mass.slab_by_face mass.roof_by_face mass.floors
@commands mass.wall_by_face mass.curtain_by_face mass.slab_by_face mass.roof_by_face mass.floors
@see masses walls floors roofs curtain_walls

Aus einer Form entstehen echte Bauelemente: Wände und Vorhangfassaden auf vertikalen Flächen, Decken auf horizontalen, Dächer auf oberen. Die Bindung erfolgt über die Flächenbezeichnung, die Elemente folgen daher der Form.

## steps
1. Einen Befehl ausführen und in 3D auf eine Fläche einer Form klicken.
2. [[cmd:mass.floors]] - "Baukörpergeschosse": Schnitte der Form auf Geschosshöhen, Deckenflächen werden sofort berechnet.
3. [[cmd:mass.wall_by_face]] - eine vertikale Fläche anklicken; [[cmd:mass.curtain_by_face]] erzeugt eine Vorhangfassade.
4. [[cmd:mass.slab_by_face]] - eine horizontale Fläche (eine Decke) anklicken; [[cmd:mass.roof_by_face]] - eine obere oder geneigte Fläche (ein Dach) anklicken.
5. Die Form ändern (`Push/Pull`, Versatz): Wände und Decken werden neu aufgebaut.
6. Fehlt eine Fläche, bleibt das Element mit einer Warnung bestehen - neu binden.

## keys
- `Enter` - anwenden
- `Esc` - beenden
- `Ctrl+Z` - rückgängig, einschließlich der Bindungskaskade

## tips
- Wird eine Form gelöscht, werden gebundene Elemente per Kaskade behandelt; Rückgängig stellt alles wieder her.
- Wand- und Deckenschichten ergeben sich aus dem gewählten Typ: [[topic:wall_layers]].
- Gut für schnelle Varianten: den Baukörper ändern, ohne das Gebäude neu zu zeichnen.
