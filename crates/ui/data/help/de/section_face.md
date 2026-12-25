# Schnitt auf einer Fläche und gedrehter Schnittbereich
@tags Schnitt, Schnittebene, Fläche, Schnittbereich, drehen, umkehren
@context view.section_face view.section_flip
@commands view.section_face view.section_flip view.section_box
@see section_box sections_elevations measuring_3d

Eine Schnittebene lässt sich auf jede Fläche des Modells legen, und der Schnittbereich lässt sich um die senkrechte Achse drehen.

## steps
1. 3D öffnen, [[cmd:view.section_face]] ausführen und eine Fläche anklicken. Der Schnitt liegt auf dieser Fläche.
2. Den Pfeil ziehen oder den Versatz in Projekteinheiten eingeben, um die Ebene zu verschieben.
3. Die Ebene mit dem runden Griff drehen oder den Winkel eingeben.
4. Mit [[cmd:view.section_flip]] die andere Seite wegschneiden.
5. Für einen Bereich [[cmd:view.section_box]] einschalten und dessen Drehung eingeben.

## keys
- `Esc` - Flächenwahl abbrechen
- `Ctrl+Z` - letzte Änderung am Schnitt rückgängig

## tips
- Schnitte werden nach Material gefüllt und schraffiert. Bauteile, die sich nicht füllen lassen, werden gezählt und können ausgewählt werden.
- Eine gespeicherte Ansicht behält Ebene und Drehung. Versionen vor 2.1.1 zeigen nur den Bereich.
