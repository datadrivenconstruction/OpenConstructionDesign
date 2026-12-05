# Prüfungen, Klassifizierung, Vergleich
@tags Prüfung, IDS, Regeln, Klassifizierung, Vergleich, Diff
@context data.check data.classify data.compare view.diff
@commands data.check data.classify data.compare view.diff mod.explain
@see warnings clash linked_models

Prüfungen wenden Regeln (auch IDS) auf das Modell an; Klassifikatoren weisen Elementen Codes zu; der Vergleich zeigt Unterschiede zwischen Versionen.

## steps
1. `CK` ([[cmd:data.check]]) - einen Regelsatz wählen und starten. Verstöße werden aufgelistet; ein Klick wählt das Element.
2. Korrigieren und erneut prüfen - das grüne Zeichen in der Statusleiste zeigt das Ergebnis.
3. Klassifizierung: `CF` ([[cmd:data.classify]]) - System und Code eingeben und den gewählten Elementen oder allen Elementen ihrer Kategorien zuweisen; das Fenster listet die bereits vorhandenen Codes. Ein System ist der Textparameter `Classification.<system>`, die Codes erscheinen daher in den Eigenschaften und in Listen.
4. Versionsvergleich: `DF` ([[cmd:data.compare]]) - eine Liste der Unterschiede; [[cmd:view.diff]] zeigt sie in 3D.
5. Nach dem "Warum ist das so" fragen: `WY` ([[cmd:mod.explain]]) listet in einfachen Sätzen auf, was das gewählte Element hält: sein Geschoss, woran Oberkante und Unterkante gebunden sind, Verbindungen, Regeln, Öffnungen, Fixierung, Gruppe, Phase und Warnungen.
6. Die Ergebnisse sind für die Weitergabe nützlich: [[topic:export]].

## keys
- `CK` prüfen, `CF` klassifizieren, `DF` vergleichen, `WY` erklären
- `Ctrl+Alt+I` - Prüfungsbereich

## tips
- Regelsätze werden in einer Datei gespeichert und lassen sich auf verschiedene Projekte anwenden.
- Für Massenkorrekturen der Befunde [[topic:query_bulk]] verwenden.
- Modellwarnungen sind ein eigener Bereich: [[topic:warnings]].
