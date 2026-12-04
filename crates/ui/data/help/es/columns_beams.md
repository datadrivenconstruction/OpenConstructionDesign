# Columnas y vigas
@tags columna, pilar, viga, estructural, miembro, column, beam, structural, member
@context arch.column str.column str.beam struct.beam_pick str.at_grids
@commands arch.column str.column str.beam str.at_grids str.beam_system
@see grids structure

Las columnas y vigas son arquitectónicas (`CL`) o estructurales (`SC`, `BM`). Los perfiles son secciones estándar o personalizadas de la biblioteca.

## steps
1. Columna: escribe `SC` ([[cmd:str.column]]) o `CL` ([[cmd:arch.column]]); elige un tipo y haz clic en un punto. Columnas en las intersecciones de la rejilla de ejes: [[cmd:str.at_grids]].
2. `Space` gira la columna 90 grados antes de colocarla; las cotas temporales a los ejes y muros vecinos se pueden editar escribiendo una longitud.
3. Viga: `BM` ([[cmd:str.beam]]): punto inicial y final; el tipo de sección y la cota están en la barra de opciones; la herramienta encadena vigas (el final de una es el inicio de la siguiente). `Space` intercambia inicio y final.
4. Los extremos y la cota de la viga se arrastran con los tiradores; el giro y la altura del perfil se editan en las propiedades.
5. Ajuste a la rejilla de ejes: `Tab` recorre los ajustes, la columna queda exactamente en la intersección de ejes.
6. Una serie de vigas con una separación se crea con [[cmd:str.beam_system]] ([[topic:structure]]).

## keys
- `CL` / `SC` - columna, `BM` - viga
- `Space` - girar 90 grados (columna), intercambiar extremos (viga)
- `Tab` - ajuste
- `Enter` / `Esc` - terminar / salir

## tips
- En la barra de opciones una columna tiene un desfase de base y una parte superior (el nivel superior o una altura).
- Los perfiles se pueden cargar desde la biblioteca: [[topic:families]].
- Las vigas y columnas se exportan a IFC con sus secciones.
