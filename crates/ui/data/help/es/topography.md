# Toposolid
@tags terreno, topografía, superficie, puntos, plataforma, curvas de nivel, toposolid, emplazamiento, terrain, topography, surface, points, pad, contours, site
@context site.toposolid site.edit_points
@commands site.toposolid site.toposolid_import site.boundary site.subregion site.pad site.smooth site.flatten site.edit_points site.contours site.properties
@see coordinates views_3d levels

Un toposolid es la superficie del emplazamiento construida a partir de puntos con cotas. Los comandos están en la pestaña "Arquitectura", grupo de emplazamiento.

## steps
1. Toposolid por puntos: [[cmd:site.toposolid]]: haz clic en puntos de la planta, un número + `Enter` define la cota de los puntos siguientes, `Enter` lo crea.
2. Toposolid a partir de un archivo de levantamiento: [[cmd:site.toposolid_import]]: puntos CSV, TXT, XYZ, PTS, TSV, o DXF e IFC.
3. Límite del toposolid: [[cmd:site.boundary]]; una subregión con su propio material: [[cmd:site.subregion]].
4. Plataforma de edificio: [[cmd:site.pad]]: dibuja el contorno, un número + `Enter` define la cota; los volúmenes de desmonte y relleno se muestran en la barra de estado.
5. Suavizar o aplanar una región: [[cmd:site.smooth]], [[cmd:site.flatten]]; puntos individuales: [[cmd:site.edit_points]] (en 3D arrastra el tirador en vertical).
6. Las curvas de nivel se muestran y ocultan con [[cmd:site.contours]]; propiedades del emplazamiento: [[cmd:site.properties]].

## keys
- `Enter` - terminar el contorno o aplicar
- `Backspace` - quitar el último punto
- `Esc` - salir

## tips
- El terreno es cómodo de preparar a partir de una referencia subyacente DWG o PDF ([[topic:import_cad]]).
- Posición del proyecto respecto a las coordenadas compartidas: [[topic:coordinates]].
- En emplazamientos grandes debe haber suficientes puntos para que la superficie no se hunda entre ellos.
