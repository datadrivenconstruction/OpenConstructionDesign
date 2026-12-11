# Neu in 2.0
@tags 2.0, neu, Version, Neuigkeiten, Start, erstes Projekt, ERP, KI
@commands help.whats_new help.tutorial ai.ask erp.panel
@see getting_started ai_assistant erp_link

Version 2.0 bringt ein ganzes Projekt aus einer Beschreibung, eine KI, die jeden Befehl des Editors nutzen kann, eine ERP-Verbindung in beide Richtungen und einen neuen Startbildschirm. Alle bisherigen Projekte öffnen sich wie zuvor.

## steps
1. Der Startbildschirm: zuletzt verwendete Projekte mit Vorschau, „Projekt beschreiben“ für die KI, Vorlagen metrisch oder imperial für ein neues Projekt und „Aus ERP öffnen“ für eine `.ddclink`-Linkdatei (der Editor fragt, bevor er sich verbindet).
2. Erstes Projekt in vier Schritten: ein Raum, eine Tür, ein Fenster und die 3D-Ansicht, jeder Schritt wird beim Arbeiten geprüft und lässt sich überspringen. Er startet vom Startbildschirm; das längere Tutorial ist [[cmd:help.tutorial]].
3. Eine Beschreibung, ein Projekt: Beschreiben Sie das Gebäude der KI ([[cmd:ai.ask]]) mit einem Raumprogramm je Geschoss. Zuerst die Räume, dann Geschosse, Treppen mit Türen zu jedem Raum, eine Decke je Geschoss und das Dach. Bitten Sie um eine Serie von Varianten: Jede wird geplant und bewertet, gebaut wird die beste (oder die, die Sie nennen). Die Prüfungen des Hauses stehen vor dem Anwenden auf der Plankarte; siehe [[topic:ai_assistant]].
4. Jeder Befehl des Editors ist für die KI erreichbar, über dieselben Befehle wie die Werkzeuge: Gruppen, Phasen und Phasenfilter, Beschriftungen und Nummerierung, Suchen und Ersetzen, Gauben, Hinweistexte mit Führungslinie, Maßketten, Flächenbegrenzungen, gespeicherte 3D-Ansichten, gesperrte Werte und eigene Schriftfelder. Wählen Sie neben dem Eingabefeld, wie oft die KI zuerst fragt: Einfach machen, Ausgewogen oder Frag mich.
5. ERP-Verbindung 2.0: Im ERP ausgewählte Elemente werden im Modell eingerahmt, die Statuszeile nennt, wie viele gefunden wurden; eine Revision mit drei Klicks über [[cmd:erp.panel]] veröffentlichen und sehen, ob das ERP die letzte angenommen oder abgelehnt hat, mit Kommentar; siehe [[topic:erp_link]].
6. Editor: den Endgriff einer Bemaßung auf einen neuen Punkt ziehen; Schnitte und Ansichten erhalten einen Zuschneiderahmen und eine hintere Schnitttiefe; Wände, deren Oberkante die nächste Ebene erreicht, folgen dieser Ebene, wenn sie verschoben wird; die Leiste des Wandwerkzeugs setzt Bezugslinie, Versatz und Kette; Raumstempel zeigen ihre Nummer immer vollständig.
7. Dokumente: Flächenpläne nach DIN 277 mit Kategorien, Summen je Geschoss, Farbfüllung und einer Tabelle für Pläne; ein eigenes Schriftfeld auf Plänen, in PDF und DXF.
8. IFC: Projektparameter mit einer Eigenschaftssatz-Gruppe werden in diesen Satz geschrieben und beim Import zurückgelesen; CSV- und XLSX-Exporte enthalten die IFC-GlobalId jedes Elements.

## keys
- `F1` - Hilfe zu dem, was unter dem Mauszeiger liegt

## tips
- Die KI lädt selten genutzte Werkzeuge erst bei Bedarf, und zwischengespeicherte Eingaben zählen zu ihrem niedrigeren Preis zum Limit einer Anfrage; lange Aufträge brechen so seltener ab.
- Preise und Leistungen bleiben im ERP; der Editor sendet Mengen, Materialien und das Modell.
- Der Offline-Generator für eine Projektbeschreibung bleibt erhalten, für die Arbeit ohne KI.
- Die vollständige Liste der Änderungen jeder Version: [[cmd:help.whats_new]].
