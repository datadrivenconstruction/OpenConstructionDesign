# Importación de DWG y DXF
@tags DWG, DXF, dibujo, referencia subyacente, CAD, importar, drawing, underlay, import
@context mgr.import_cad
@commands mgr.import_cad mgr.import_pdf mod.measure
@see import_pdf units levels

Un dibujo `.dwg` o `.dxf` se coloca en un nivel como referencia subyacente: traza muros y rejillas de ejes sobre él. Los bloques (INSERT) se expanden; se lee DXF a partir de R2000.

## steps
1. Ejecuta `IC` ([[cmd:mgr.import_cad]]) o `Ctrl+O`: la ventana "Importar"; elige el archivo (se pueden colocar varios archivos a la vez, cada uno en su propio nivel o en uno nuevo).
2. En la ventana "Importar dibujo" define las unidades (automáticas según el archivo, mm, cm, m, pulgada, pie): una discrepancia hace que todo sea cientos de veces mayor o menor.
3. Elige el origen: como en el archivo, esquina inferior izquierda en (0, 0), o alineado con el primer dibujo; añade un desplazamiento X / Y en metros si es necesario y pulsa "Colocar".
4. Comprueba una cota conocida con la referencia subyacente mediante el comando de medición `MS` ([[cmd:mod.measure]]) para asegurarte de que la escala es correcta.
5. Traza muros (`WA`) y rejillas de ejes (`GR`) sobre la referencia subyacente; los ajustes funcionan con sus líneas. El panel "Capas..." también tiene un modo de trazado: haz clic en una línea para obtener un muro del tipo actual.
6. El panel "Capas..." activa y desactiva el dibujo y sus capas, los pone en medio tono, mueve / gira / copia el dibujo y lo elimina.

## keys
- `IC` - importar DWG/DXF
- `IC` - importar DWG/DXF (de nuevo)
- `Tab` - recorrer ajustes, incluidas las líneas de la referencia subyacente

## tips
- Con las unidades en "automático", la escala se lee de la cabecera del archivo; compruébala midiendo una dimensión conocida.
- La ventana "Dibujo -> BIM..." reconoce muros y otros elementos del dibujo, con vista previa y reglas de bloques.
- Una página `.pdf` rasterizada o vectorial se coloca por separado: [[topic:import_pdf]].
