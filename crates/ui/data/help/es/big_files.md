# Modelos pesados
@tags archivos grandes, rendimiento, lento, LOD, nivel de detalle, large files, performance
@commands view.section_box mod.isolate view.hide_cat view.detail_level mgr.purge
@see section_box visibility views_3d import_rvt

Los modelos grandes se cargan en segundo plano y siguen respondiendo si limitas lo que se dibuja. Las herramientas principales son el aislamiento, un cuadro de sección, ocultar categorías y el nivel de detalle.

## steps
1. Un archivo `.rvt` o `.ifc` se carga desde la ventana "Importar" ([[topic:import_rvt]], [[topic:import_ifc]]); la carga de un `.rvt` se ejecuta en segundo plano con una barra de progreso y un botón Cancelar en esa ventana.
2. En 3D limita la escena con un cuadro de sección alrededor de una planta o zona: `BX` ([[cmd:view.section_box]]).
3. Aísla lo que necesites: `HI` ([[cmd:mod.isolate]]); para ocultar una categoría completa: [[cmd:view.hide_cat]].
4. Reduce el nivel de detalle de la vista: [[cmd:view.detail_level]].
5. Eliminación de tipos y familias sin usar: [[cmd:mgr.purge]].

6. Un archivo de modelo grande se puede abrir en segundo plano: [[cmd:mgr.open_big]]; la caché de mallas ([[cmd:mgr.mesh_cache]]) acelera el 3D de las mallas importadas. En 3D una categoría se puede ocultar temporalmente: [[cmd:view.hide_cat_3d]].

## keys
- `BX` - cuadro de sección, `HI` - aislar, `HC` - ocultar categoría
- `HR` - mostrar todo

## tips
- Trabaja en la planta del nivel que necesites y usa el 3D solo para comprobar.
- Importa un `.rvt` o `.ifc` grande por partes: primero los niveles necesarios ([[topic:import_rvt]]).
- Con un cuadro de sección la escena se dibuja solo dentro del cuadro: cuanto menor es, más rápido es el fotograma.
