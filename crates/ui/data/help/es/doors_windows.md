# Puertas y ventanas
@tags puerta, ventana, hueco, apertura, bisagra, door, window, opening, swing, hinge
@context arch.door arch.window sel:opening mod.distribute
@commands arch.door arch.window mod.distribute mod.change_type arch.opening
@see walls openings_shafts families

Las puertas y ventanas se insertan en muros; el hueco del muro y sus capas se construyen automáticamente y siguen al elemento cuando se mueve.

## steps
1. Escribe `DO` ([[cmd:arch.door]]) o `WN` ([[cmd:arch.window]]).
2. Elige un tipo en la barra de opciones (ancho, alto, antepecho) o carga uno de la biblioteca: [[topic:families]].
3. Sitúa el cursor sobre un muro: la vista previa se ajusta al eje del muro y muestra un error si el elemento no cabe (fuera del muro, por encima, solapado con otro).
4. `Space` - invierte el lado, `F` - invierte la bisagra.
5. Haz clic para insertar. O escribe un número y pulsa `Enter`: es la distancia desde el extremo del muro más cercano al cursor hasta el borde del hueco.
6. Coloca una fila de ventanas idénticas con [[cmd:mod.distribute]] (`DB`): elige una puerta o ventana, escribe una cantidad y pulsa `Enter`; `Space` alterna separación igual / paso.

## keys
- `DO` - puerta, `WN` - ventana
- `Space` - lado, `F` - bisagra
- `DB` - distribuir a lo largo del muro

## tips
- Cambia el tipo de la selección con `CY` ([[cmd:mod.change_type]]).
- Una puerta seleccionada muestra cotas temporales; haz clic en un número y escribe un valor nuevo.
