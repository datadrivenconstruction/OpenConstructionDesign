# Ausstattung und Endgeräte
@tags Ausstattung, Armatur, Leuchte, Steckdose, Luftdurchlass
@context mep.equipment mep.terminal mep.fixture mep.device mep.light
@commands mep.equipment mep.terminal mep.fixture mep.device mep.light mep.connect
@see mep mep_systems components

Geräte werden wie Bauteile platziert, haben aber Anschlüsse, an die Trassen anschließen.

## steps
1. Ausstattung - `ME` ([[cmd:mep.equipment]]): Sie wird wie ein Bauteil platziert ([[topic:components]]).
2. Luftdurchlässe, Sanitärobjekte, Elektrogeräte und Leuchten: [[cmd:mep.terminal]], [[cmd:mep.fixture]], [[cmd:mep.device]], [[cmd:mep.light]].
3. In der Optionsleiste einen Typ wählen, die Position anklicken; `Space` dreht um 90 Grad.
4. Eine Trasse an den Anschluss eines Geräts anbinden: `CN` ([[cmd:mep.connect]]).
5. Alles zu einem System zusammenfassen: [[topic:mep_systems]].

## keys
- `ME` - Ausstattung
- `Space` - um 90 Grad drehen

## tips
- Neue Familien werden über die Bibliothek geladen ([[topic:families]]).
