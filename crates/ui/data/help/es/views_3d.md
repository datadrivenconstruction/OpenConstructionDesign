# La vista 3D
@tags 3D, sombras, estilo visual, realista, sombreado, shadows, display style, realistic, shaded
@context view.3d view.style view:3d
@commands view.3d view.style view.thin_lines view.section_box
@see navigation_3d section_box big_files

La vista 3D muestra todo el modelo a la vez, con sombras y una ordenación correcta del vidrio.

## steps
1. Abre el 3D: `Ctrl+3` ([[cmd:view.3d]]).
2. Controla la cámara con el ratón ([[topic:navigation_3d]]).
3. Estilo visual: `VS` ([[cmd:view.style]]): sombreado, colores uniformes, líneas ocultas, estructura alámbrica, rayos X. Visibilidad de categorías en 3D: [[cmd:view.vg_3d]]; la vista se puede guardar ([[cmd:view.save_3d]]).
4. Limita el modelo con un cuadro de sección ([[topic:section_box]]) para mirar el interior.
5. La selección, los tiradores y la edición en 3D funcionan como en planta.

## keys
- `Ctrl+3` - vista 3D
- `F` - encajar

## tips
- En un modelo pesado usa un cuadro de sección o aísla la parte que necesites ([[topic:big_files]]).
