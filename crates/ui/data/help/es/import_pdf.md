# PDF como referencia subyacente
@tags PDF, referencia subyacente, planta, escala, trazar, underlay, plan, scale, trace
@context mgr.import_pdf
@commands mgr.import_pdf mod.measure
@see import_cad units

Una página `.pdf` con una planta se coloca en un nivel como referencia subyacente: traza muros sobre ella. Las líneas vectoriales del PDF participan en el ajuste.

## steps
1. Ejecuta `IP` ([[cmd:mgr.import_pdf]]) o elige el `.pdf` en la ventana "Importar" (`Ctrl+O`).
2. En la ventana "Importar dibujo" elige el nivel, las unidades y el origen.
3. Define "Escala del PDF 1:" (100 por defecto): la hoja se escala con esta proporción. La calibración por dos puntos no está disponible.
4. Pulsa "Colocar". La referencia subyacente se puede mover y girar en el panel "Capas..." (ángulo, desplazamiento).
5. Traza muros con `WA`; los ajustes capturan las líneas vectoriales del PDF.
6. Verifica las longitudes con una dimensión conocida mediante el comando de medición `MS` ([[cmd:mod.measure]]).

## keys
- `IP` - referencia subyacente PDF
- `MS` - medir

## tips
- Un PDF con líneas vectoriales se ajusta bien; un escaneado rasterizado no tiene líneas a las que ajustarse.
- La escala es solo una proporción: compruébala con una dimensión conocida y corrige la proporción si es necesario.
