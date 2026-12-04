# Rückgängig und Verlauf
@tags rückgängig, wiederholen, Verlauf, Journal
@context edit.undo edit.redo app.history
@commands edit.undo edit.redo app.history
@see autosave modify

Jede Aktion wird in das Modelljournal geschrieben: eine Geste, ein Eintrag. Rückgängig und Wiederholen sind unbegrenzt in der Schrittzahl, und abgeschlossene Arbeit geht nie verloren.

## steps
1. `Ctrl+Z` ([[cmd:edit.undo]]) - rückgängig; `Ctrl+Y` oder `Ctrl+Shift+Z` ([[cmd:edit.redo]]) - wiederholen.
2. Innerhalb einer unfertigen Geste verwirft `Ctrl+Z` den ganzen Entwurf (die eingegebenen Punkte), das Journal bleibt unberührt; `Backspace` entfernt nur die getippte Ziffer.
3. Gibt es nichts mehr rückgängig zu machen, meldet dies die Statuszeile.
4. Jede abgeschlossene Operation ist ein Rückgängig-Schritt, auch Massenoperationen.
5. Ein `.xlsx`-Import, eine Typänderung und eine Abfrage mit `->` werden in einem Schritt rückgängig gemacht.
6. Speichern und Autosave: [[topic:autosave]].

## keys
- `Ctrl+Z` - rückgängig, `Ctrl+Y` / `Ctrl+Shift+Z` - wiederholen
- `Backspace` - getippte Ziffer löschen (löscht nie Elemente)

## tips
- Eine neue Aktion nach Rückgängig verwirft den Wiederholen-Zweig.
- Alles Gelöschte lässt sich mit Rückgängig wiederherstellen; der Editor löscht nie selbst die Dateien.
