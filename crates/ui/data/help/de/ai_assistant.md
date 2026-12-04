# KI-Assistent
@tags KI, AI, Assistent, erklären, fragen, Vorschläge
@context ai.ask ai.panel ai.explain ai.fix
@commands ai.ask ai.panel ai.settings ai.what_sent ai.audit ai.explain ai.fix mod.explain
@see warnings checks_compare command_palette

Der KI-Assistent führt Aufgaben anhand einer Beschreibung aus, erklärt die Auswahl und schlägt Korrekturen für Prüfergebnisse vor. Jede Aktion wird vorab angezeigt und lässt sich wie üblich rückgängig machen.

## steps
1. `Ctrl+J` ([[cmd:ai.ask]]) drücken und die Aufgabe in eigenen Worten beschreiben: "in jedem Raum eine Tür setzen".
2. Beim ersten Mal ein Modell verbinden ([[cmd:ai.settings]]): lokal oder Cloud. Der Schlüssel bleibt im sicheren Speicher des Systems; für eine Cloud-Adresse fragt das Projekt nach der Zustimmung.
3. Der Assistent zeigt einen Plan: wie viele Elemente erstellt, geändert, gelöscht werden. Mit dem Mauszeiger über einen Eintrag wird er im Grundriss und in 3D angezeigt; unerwünschte Einträge abwählen.
4. `Ctrl+Enter` wendet die markierten Einträge an, die Schaltfläche "Ablehnen" verwirft den Plan.
5. Ein Element wählen und `AE` ([[cmd:ai.explain]]) ausführen: Der Assistent erklärt, was es ist und woher seine Maße stammen.
6. Nach den Prüfungen `AF` ([[cmd:ai.fix]]) ausführen - Korrekturvorschläge für jede Anmerkung.
7. Angewendete Änderungen bilden einen Eintrag im Verlauf: `Ctrl+Z` macht sie rückgängig.
8. Eine exakte geometrische Erklärung ohne KI - `WY` ([[cmd:mod.explain]]).

## keys
- `Ctrl+J` - fragen / ausführen
- `AE` - Auswahl erklären, `AF` - Korrekturen
- `Ctrl+Z` - rückgängig

## tips
- Genau formulieren: Kategorie, Geschoss, Wert.
- Das Ergebnis immer in 3D oder im Grundriss prüfen.
- Vorschläge werden nicht ohne Bestätigung angewendet.
- [[cmd:ai.what_sent]] zeigt die Anfragen so, wie sie gesendet wurden.
