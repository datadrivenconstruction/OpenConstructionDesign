# Losas
@tags losa, forjado, suelo, capas, floor, slab, layers, deck
@context arch.floor str.slab sel:floor
@commands arch.floor str.slab ctx.floor.shape mass.slab_by_face
@see shape_edit openings_shafts roofs

Una losa es un elemento de varias capas con un contorno, un espesor y un tipo. Una losa arquitectónica se crea con `FL`, una losa estructural con `SB`.

## steps
1. Escribe `FL` ([[cmd:arch.floor]]) o `SB` ([[cmd:str.slab]]).
2. Haz clic dentro de un bucle cerrado de muros: el contorno se detecta automáticamente. `Space` alterna: por ejes / por caras interiores (la vista previa muestra el área).
3. O dibuja el contorno por puntos, escribiendo las longitudes.
4. Elige el tipo y el nivel en el panel de opciones; el desfase de altura se define en las propiedades.
5. Termina con `Enter`; la losa aparece en todas las vistas y en las mediciones.
6. Las losas que ya existen (del ejemplo, de IFC o de un formulario) se editan con [[topic:shape_edit]].

## keys
- `FL` - losa, `SB` - losa estructural
- `Space` - por ejes / por caras
- `Enter` - terminar, `Esc` - salir
- `Backspace` - quitar el último punto

## tips
- Los huecos de losa están en [[topic:openings_shafts]]; los patinillos cortan todas las losas que atraviesan.
- Una losa sobre una cara de masa: [[cmd:mass.slab_by_face]] ([[topic:mass_by_face]]).
