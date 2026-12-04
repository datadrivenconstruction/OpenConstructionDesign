# Niveles
@tags nivel, planta, cota de planta, elevación, altura, level, storey, floor level, elevation, height
@context mgr.level arch.level str.level mgr.level_rename mgr.level_delete view.level_up view.level_down view.underlay
@commands mgr.level arch.level mgr.level_rename mgr.level_delete view.level_up view.level_down view.underlay view.plan
@see grids walls navigation_2d

Los niveles definen las alturas: los muros, las losas y las plantas se vinculan a ellos. Una vista de planta siempre pertenece a un nivel, y los elementos nuevos se dibujan en él.

## steps
1. Cambia de nivel y consulta sus cotas en el navegador de proyecto o en una sección / alzado ([[topic:sections_elevations]]).
2. Ejecuta [[cmd:mgr.level]] (`LV`): el cuadro de diálogo "Nuevo nivel" pide un nombre y una cota en metros (por ejemplo `3,000`); el nivel se crea y se activa.
3. Una vista de planta siempre pertenece al nivel activo; [[cmd:view.plan]] vuelve a la planta.
4. [[cmd:mgr.level_rename]] (`LR`) abre el cuadro de diálogo "Nivel" del nivel actual (nombre y cota); [[cmd:mgr.level_delete]] (`LX`) elimina el nivel actual.
5. Cambia de planta con `Ctrl+PageUp` / `Ctrl+PageDown`.
6. Para alinear muros, activa la referencia subyacente del nivel inferior: `UL` ([[cmd:view.underlay]]).

## keys
- `LV` - nuevo nivel
- `LR` - renombrar / cambiar cota, `LX` - eliminar
- `Ctrl+PageUp` / `Ctrl+PageDown` - nivel superior / inferior
- `UL` - referencia subyacente del nivel inferior

## tips
- Los muros vinculados a un nivel siguen su cota; la parte superior de un muro se puede vincular al nivel superior ([[topic:wall_profile]]).
- Las marcas y extensiones de los niveles son propias de cada vista y se pueden arrastrar con los tiradores en una sección.
