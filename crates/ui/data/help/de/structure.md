# Tragwerkselemente
@tags Fundament, Streifenfundament, Bodenplatte, Verband, Bewehrung, Trägerlage, Tragwerk
@context str.footing str.strip_footing str.raft str.brace str.beam_system str.rebar str.analytical
@commands str.footing str.strip_footing str.raft str.brace str.beam_system str.rebar str.analytical str.wall str.slab
@see columns_beams grids floors

Die Registerkarte "Tragwerk" fasst tragende Elemente zusammen: Wände und Platten, Stützen und Träger, Fundamente, Aussteifungen, Bewehrung und das statische Modell.

## steps
1. Derzeit verfügbar: tragende Wand `SW` ([[cmd:str.wall]]), Stütze und Träger ([[topic:columns_beams]]), Raster ([[topic:grids]]), Deckenöffnung `SO` ([[topic:openings_shafts]]).
2. Einzelfundament `FT` ([[cmd:str.footing]]): eine Stütze oder einen Punkt anklicken, `Space` dreht; Streifenfundament `SF` ([[cmd:str.strip_footing]]) entlang einer Wand oder über zwei Punkte; Fundamentplatte `FR` ([[cmd:str.raft]]) nach Kontur. Unter allen Stützen auf einmal: [[cmd:str.footing_all]].
3. Trägerlage `BS` ([[cmd:str.beam_system]]) nach Kontur, `Space` legt die Trägerrichtung fest; Verband `BR` ([[cmd:str.brace]]) und Fachwerk ([[cmd:str.truss]]) über zwei Punkte. Ein Diagrid, eine Gitterschale oder ein Seilnetz ([[cmd:str.gridshell]]) nimmt zwei Grundrissecken: eine Kuppel auf dem einbeschriebenen Kreis, ein Tonnengewölbe entlang der langen Seite, ein Sattel oder ein ebenes Gitter; die Optionen legen Stichhöhe, Teilungen, Muster und Querschnitte fest.
4. Bewehrung `RB` ([[cmd:str.rebar]]): Stützen, Träger, Wände, Platten oder Fundamente wählen (Grundriss oder 3D) und Längsstäbe (unten, oben, seitlich, Ecken, umlaufend; gerade, L oder U, Haken 90/135/180°), Bügel (feste Anzahl, maximaler Abstand, Abstand, engere Endbereiche) oder eine zweilagige Matte (Abstand und Richtung je Fläche) wählen; die Registerkarte "Überdeckung" legt die Überdeckung je Fläche fest. Stäbe folgen jeder Änderung des Trägerelements und werden daran beschnitten. Der Biegeplan ([[cmd:str.rebar_schedule]]) listet Positionen mit Länge einschließlich Haken und Gewicht, exportiert CSV und ist zugleich eine Listenregisterkarte; [[cmd:str.rebar_delete]] entfernt die gewählten Stabsätze oder alle Stäbe der gewählten Trägerelemente. [[cmd:str.rebar_host]] (oder "Anderer Host…" in den Eigenschaften) verschiebt oder kopiert die gewählten Sätze: das neue Trägerelement wählen, `Enter` verschiebt, `Ctrl+Enter` kopiert. Die Stäbe übernehmen die Überdeckung des neuen Trägerelements; ein zu kleines Trägerelement lehnt ab und nennt den Grund.
5. Das statische Modell `AN` ([[cmd:str.analytical]]) wird aus tragenden Stützen, Trägern, Verbänden, Wänden und Platten abgeleitet: Knoten innerhalb von 5 cm werden verschmolzen, Stäbe an Knoten geteilt, Fundamente liefern Auflager. Das Fenster listet Probleme auf (freie Enden, nahe Knoten, kurze Stäbe, ungelagerte Teile), legt eingespannte/gelenkige Endfreigaben und Endversätze für das gewählte Element fest und exportiert JSON ([[cmd:str.analytical_export]]). Der IFC-Export schreibt Stäbe und das statische Analysemodell.

## keys
- `SW` - tragende Wand, `SO` - Deckenöffnung
- `Tab` - Fang, `Esc` - beenden

## tips
- Stützen und Träger: [[topic:columns_beams]]; das Raster ist die Grundlage für das Fangen: [[topic:grids]].
- Tragende Elemente nehmen an der Kollisionsprüfung teil ([[topic:clash]]).
