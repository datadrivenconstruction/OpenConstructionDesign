# Abfrage und Massenbearbeitung
@tags Abfrage, Suche, Filter, Massenbearbeitung
@context data.query mod.select_filter mod.select_similar
@commands data.query mod.select_filter mod.select_similar mod.select_same_cat_project
@see selection parameters xlsx_sync

Eine Abfrage findet Elemente nach Kategorie und Bedingungen und kann das Ergebnis in einer Operation ändern. Das Abfragefeld befindet sich in der Palette `Ctrl+K`; dieselbe Engine steht als [[cmd:data.query]] (`QY`) zur Verfügung.

Das Fenster [[cmd:data.query]] (`QY`) liest die Abfrage während der Eingabe: die Anzahl und eine Zusammenfassung nach Kategorie oder den Fehler in einfachen Worten. Die Hauptschaltfläche wählt das Ergebnis aus oder ändert es mit `->` in einer Operation; eine gültige Abfrage lässt sich als Projektfilter speichern, und ein Klick auf einen gespeicherten Filter wählt, was er findet.

## steps
1. `Ctrl+K` drücken und eine Abfrage eingeben: `doors width>900` oder `walls type=Masonry 200 level=2`.
2. Bedingungen mit `and`, `or`, `not` und Klammern kombinieren: `windows or doors`.
3. Das Ergebnis zeigt die Trefferzahl; eine Zeile wählen, um die Treffer in der Ansicht auszuwählen.
4. Für eine Massenänderung `->` anhängen: `doors width>900 -> width=width+100`.
5. Eine angewendete Änderung ist eine Operation: `Ctrl+Z` macht sie vollständig rückgängig.
6. Häufige Abfragen als Projektfilter speichern; "Ähnliche wählen" ist `Ctrl+Shift+A` ([[cmd:mod.select_similar]]).

## keys
- `Ctrl+K` - Palette mit Abfrage
- `Enter` - ausführen, `Esc` - schließen

## tips
- Operatoren: `=`, `<>`, `<`, `>`, `<=`, `>=`, `~` (enthält). Ein einzelnes Wort passt auf Typ, Name und Tag.
- Schlüsselwörter funktionieren auch in jeder unterstützten Sprache der Oberfläche.
- Längen ohne Einheit sind in Projekteinheiten; `1.2m` ist möglich.
