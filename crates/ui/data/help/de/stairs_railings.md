# Treppen, Geländer, Rampen
@tags Treppe, Geländer, Handlauf, Rampe
@context arch.stair arch.railing arch.ramp
@commands arch.stair arch.railing arch.ramp
@see levels floors openings_shafts

Eine Treppe verbindet zwei Geschosse; Geländer werden entlang eines Laufs und Podests erzeugt; eine Rampe ist eine geneigte Fläche mit gegebenem Gefälle.

## steps
1. `ST` ([[cmd:arch.stair]]) eingeben, den Anfang des Laufs und dann sein Ende anklicken; die Vorschau zeigt "N Steigungen von M".
2. In der Optionsleiste Basis- und Obergeschoss, die Breite und die Ausrichtungslinie (Mitte / links / rechts) festlegen; "Auto-Geländer" erzeugt das Geländer an beiden Kanten im selben Schritt.
3. Die Anzahl der Steigungen wird aus der Höhe zwischen den Geschossen berechnet; der Auftritt beträgt 0.28 m.
4. Ein eigenständiges Geländer - `RL` ([[cmd:arch.railing]]): die Pfadpunkte anklicken und `Enter` drücken, oder "Host wählen" verwenden und eine Treppe anklicken.
5. Rampe: `RA` ([[cmd:arch.ramp]]).
6. Ein Loch in der darüberliegenden Decke mit einem Schacht `SH` ausschneiden ([[topic:openings_shafts]]).

## keys
- `ST` - Treppe, `RL` - Geländer
- `Enter` - Geländerpfad abschließen, `Esc` - beenden

## tips
- Zuerst die Geschosse erstellen: Eine Treppe verbindet zwei vorhandene Geschosse ([[topic:levels]]).
