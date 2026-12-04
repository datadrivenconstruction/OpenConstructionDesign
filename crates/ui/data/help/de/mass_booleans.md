# Boolesche Operationen an Formen
@tags Vereinigung, Subtraktion, Schnittmenge, Boolesch, verbinden, schneiden
@context mass.union mass.subtract mass.intersect mass.join mass.unjoin mass.cut
@commands mass.union mass.subtract mass.intersect mass.join mass.unjoin mass.cut
@see masses mass_by_face

Boolesche Operationen addieren, subtrahieren und schneiden Volumenkörper. Das Ergebnis bleibt bearbeitbar: Die ursprünglichen Formen verschwinden nicht.

## steps
1. Den Befehl ausführen und die Formen in 3D nacheinander anklicken.
2. Vereinigung - [[cmd:mass.union]]; Subtraktion - [[cmd:mass.subtract]] (zuerst die Form, von der abgezogen wird, dann die abzuziehende); Schnittmenge - [[cmd:mass.intersect]].
3. Für eine dauerhafte geometrische Verbindung zweier Elemente: [[cmd:mass.join]]; zum Aufheben - [[cmd:mass.unjoin]].
4. Ein Element mit einem anderen ohne Verschmelzen schneiden - [[cmd:mass.cut]] (zuerst das schneidende Element, dann das zu schneidende).
5. Das Ergebnis in 3D prüfen: Flächen nach der Operation erhalten Bezeichnungen.
6. Jede Operation wird mit einem `Ctrl+Z` rückgängig gemacht.

## keys
- `Ctrl+Z` - rückgängig
- `Esc` - Befehl verlassen

## tips
- Leerkörper (`mass.void`) sind dieselbe Subtraktion, aber umkehrbar und parametrisch: [[topic:masses]].
- Boolesche Ergebnisse werden validiert: Ein ungültiger Volumenkörper wird nicht erzeugt, und der Grund wird angezeigt.
- Auf Flächen aufgebaute Elemente werden nach der Operation auf die neuen Flächen übertragen.
