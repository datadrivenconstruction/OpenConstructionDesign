# Cotas
@tags cota, cota de elevación, cota temporal, medir, dimension, spot elevation, temporary dimension, measure
@context ann.dim ann.dim_angular ann.dim_radial ann.spot_elev ann.dim_auto mod.measure
@commands ann.dim ann.dim_angular ann.dim_radial ann.spot_elev ann.dim_auto mod.measure
@see tags_text units snaps

Las cotas son permanentes (una anotación de la vista) o temporales (se muestran al colocar o seleccionar un elemento); el número de una cota temporal se puede editar.

## steps
1. Cota lineal: `DI` ([[cmd:ann.dim]]): haz clic en las referencias una tras otra (`Tab` cambia eje / cara) y luego haz clic en un espacio vacío para colocar la línea de cota.
2. Cadena automática a lo largo de un muro: `AD` ([[cmd:ann.dim_auto]]): elige un muro para obtener huecos y machones. Un muro se extiende a los muros colineales que toca; varios muros seleccionados dan una cadena por cada tramo colineal contiguo. Los muros en arco se omiten, y la barra de estado indica cuántos.
3. Ángulo entre dos muros: `DA` ([[cmd:ann.dim_angular]]); radio de un muro en arco: `DR` ([[cmd:ann.dim_radial]]).
4. Cota de elevación: `SE` ([[cmd:ann.spot_elev]]).
5. Medir una distancia sin crear nada: `MS` ([[cmd:mod.measure]]).
6. Para cambiar un valor en una cota temporal, haz clic en el número y escribe uno nuevo.

## keys
- `DI` `DA` `DR` - cota lineal, angular, radial
- `AD` - cadena de muro, `SE` - cota de elevación
- `MS` - medir
- `Tab` - cambiar eje / cara al elegir una referencia

## tips
- Unidades y precisión: [[topic:units]]; puedes escribir `3500`, `3.5m`, `12'6"`.
- Las cotas se ajustan a las rejillas de ejes y a las caras de los muros: usa `Tab` para alternar entre ellas.
- Las cotas temporales muestran las distancias a los muros y ejes vecinos mientras colocas un elemento.
