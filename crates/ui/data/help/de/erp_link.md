# ERP-Verbindung
@tags ERP, Revision, veröffentlichen, senden, Prüfung, Verbindung, Paket, link, publish
@context erp.panel erp.check
@commands erp.panel erp.check
@see export files_projects web_editor

Die ERP-Seite im rechten Dock zeigt, was für das ERP bereit ist, was fehlt, was sich seit dem letzten Senden geändert hat und was gesendet würde. Preise und Leistungen gibt es nur im ERP.

## steps
1. Seite öffnen: [[cmd:erp.panel]] (`Ctrl+Alt+E`) oder die Registerkarte ERP im rechten Dock.
2. Modell prüfen: [[cmd:erp.check]] oder „Modell prüfen“. Die Prüfung arbeitet an einer Kopie; nichts wird geändert und nichts gesendet. Ein kleines Modell wird beim Öffnen der Seite geprüft, ein größeres auf Knopfdruck.
3. Lesen Sie die Liste „n von m Elementen sind bereit“. Jedes Element nennt, was fehlt: Menge, Material oder Klassifizierung. „Anzeigen“ wählt das Element, „Nicht bereite anzeigen“ wählt alle, „Beheben“ korrigiert einen Fehler, und ein Rückgängig nimmt es zurück.
4. „Seit dem letzten Senden geändert“ listet hinzugefügte, geänderte und entfernte Elemente im Vergleich zum letzten auf diesem Computer gespeicherten Paket.
5. Zum Verbinden öffnen Sie das Projekt aus dem ERP oder die dort heruntergeladene `.ddclink`-Datei. Der Editor fragt zuerst nach und legt den Zugriffsschlüssel im Schlüsselspeicher des Systems ab.
6. „Vor dem Senden prüfen“ zeigt genau, was gesendet wird: die Elementliste mit Mengen und Materialien, die Modelldatei mit ihrer 3D-Geometrie und die Änderungen seit der letzten Revision mit Ihrer Notiz. Es wird nichts gesendet, bis Sie Senden drücken und bestätigen.
7. Veröffentlichen braucht drei Klicks: die ERP-Schaltfläche im rechten Dock, „Vor dem Senden prüfen“ und Senden. Ist das Modell noch nicht geprüft oder seitdem geändert, prüft der Klick es zuerst und öffnet die Liste, sobald die Prüfung ohne Fehler endet.
8. Unter dem Projektnamen zeigt die Seite die letzte Revision: wartet auf Annahme, angenommen oder abgelehnt, wann und von wem sie gesendet wurde, wann entschieden wurde und den Kommentar des ERP. „Status prüfen“ fragt das ERP erneut; nichts wird gesendet und die Sperre bleibt unberührt. Das ERP nennt den Entscheider nur mit einer Konto-ID, daher zeigt der Editor keinen Namen dafür.

## keys
- `Ctrl+Alt+E` - die ERP-Seite

## tips
- Eine Auswahl im ERP wählt die Elemente hier aus und zoomt auf sie; die Statuszeile nennt, wie viele gefunden wurden und wie viele nicht in diesem Modell sind. Eine Auswahl hier zeigt ihre Kalkulationszeilen im ERP; eine Auswahl ohne Modellelemente (Ansichten, Notizen) wird gemeldet.
- Ein Element behält in jeder Revision seine Identität, sodass das ERP es wiedererkennt.
- Zum Senden nehmen Sie das Projekt zur Bearbeitung; übernimmt es ein anderer Benutzer, bleiben Ihre Änderungen auf diesem Computer gespeichert.
- Solange die Verbindung besteht, meldet der Editor dem ERP alle 2 Minuten, dass Sie bearbeiten. Trennen oder Schließen des Programms gibt das Projekt frei.
- Die Verbindung gehört nur zu diesem Projekt. Ein anderes Projekt zu öffnen beendet sie, und Speichern unter erzeugt eine Kopie ohne Verbindung.
- Gesendet wird im Desktop-Programm mit ERP-Verbindung; andere Builds können nur prüfen. `ddc publish` schreibt ein Revisionspaket von der Befehlszeile ([[topic:cli_mcp]]).
