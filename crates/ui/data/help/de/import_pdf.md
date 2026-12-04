# PDF als Unterlage
@tags PDF, Unterlage, Grundriss, Maßstab, nachzeichnen
@context mgr.import_pdf
@commands mgr.import_pdf mod.measure
@see import_cad units

Eine `.pdf`-Seite mit einem Grundriss wird als Unterlage auf einem Geschoss platziert: Wände lassen sich darüber nachzeichnen. Vektorlinien der PDF nehmen am Fang teil.

## steps
1. `IP` ([[cmd:mgr.import_pdf]]) ausführen oder die `.pdf` im Fenster "Import" (`Ctrl+O`) wählen.
2. Im Fenster "Zeichnung importieren" Geschoss, Einheiten und Ursprung wählen.
3. "PDF-Maßstab 1:" festlegen (standardmäßig 100): Das Blatt wird mit diesem Verhältnis skaliert. Eine Kalibrierung über zwei Punkte ist nicht verfügbar.
4. "Platzieren" drücken. Die Unterlage lässt sich im Bereich "Layer..." verschieben und drehen (Winkel, Versatz).
5. Wände mit `WA` nachzeichnen; Vektorlinien der PDF werden von den Fängen erfasst.
6. Längen anhand eines bekannten Maßes mit dem Messbefehl `MS` ([[cmd:mod.measure]]) prüfen.

## keys
- `IP` - PDF-Unterlage
- `MS` - messen

## tips
- Eine PDF mit Vektorlinien lässt sich gut fangen; ein Rasterscan hat keine Linien zum Einrasten.
- Der Maßstab ist nur ein Verhältnis: An einem bekannten Maß prüfen und das Verhältnis bei Bedarf korrigieren.
