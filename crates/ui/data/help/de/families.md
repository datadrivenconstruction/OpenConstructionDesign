# Familien, Typen und Bibliothek
@tags Familie, Typ, Bibliothek, .rfa, Typenverwaltung
@context mgr.library mgr.load mgr.types mod.change_type
@commands mgr.library mgr.load mgr.types mgr.params mod.change_type
@see components parameters wall_layers

Eine Familie ist eine Elementvorlage; ein Typ ist ihr Satz aus Maßen und Parametern. Die Bibliothek speichert Familien; ins Projekt werden nur die benötigten geladen.

## steps
1. [[cmd:mgr.library]] öffnen - die "Bauteilbibliothek": ein Suchfeld und die Familien nach Kategorien (Möbel, Türen, Fenster, Sanitär, Beleuchtung, Ausstattung...).
2. Dort eine Familie wählen; `.rfa`-Familien aus Dateien werden über das installierte `.rvt`- / `.rfa`-Modul gelesen ([[topic:import_rvt]]).
3. Typen in [[cmd:mgr.types]] (`TY`) verwalten: erstellen, duplizieren, umbenennen, Parameter bearbeiten.
4. Typparameter werden im Parameterfenster bearbeitet ([[cmd:mgr.params]], `PA`); alle Instanzen des Typs werden gleichzeitig aktualisiert.
5. Um den Typ der Auswahl zu ändern, `CY` drücken ([[cmd:mod.change_type]]) - eine Operation, ein `Ctrl+Z`.
6. Nicht verwendete Typen mit [[cmd:mgr.purge]] (`PU`) entfernen: [[topic:files_projects]].

## keys
- `TY` - Typenverwaltung
- `PA` - Familienparameter
- `CY` - Typ ändern
- `Ctrl+Z` - rückgängig

## tips
- Der Parametereditor schreibt nur Typwerte; Formeln und Standardwerte innerhalb der Familie werden hier nicht geändert.
- Wand- und Deckenschichten sowie Bewehrungsquerschnitte sind ebenfalls Typen: [[topic:wall_layers]].
- Projektweit gemeinsam genutzte Parameter: [[topic:parameters]].
