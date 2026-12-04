# Comprobaciones, clasificación, comparación
@tags comprobación, IDS, reglas, clasificación, comparar, diferencias, check, rules, classification, compare, diff
@context data.check data.classify data.compare view.diff
@commands data.check data.classify data.compare view.diff mod.explain
@see warnings clash linked_models

Las comprobaciones aplican reglas (incluido IDS) al modelo; los clasificadores asignan códigos a los elementos; la comparación muestra las diferencias entre versiones.

## steps
1. `CK` ([[cmd:data.check]]): elige un conjunto de reglas y ejecútalo. Se listan las infracciones; al hacer clic se selecciona el elemento.
2. Corrige y vuelve a ejecutar: la marca verde de la barra de estado muestra el resultado.
3. Clasificación: `CF` ([[cmd:data.classify]]): escribe un sistema y un código y asígnalo a los elementos seleccionados o a todos los elementos de sus categorías; la ventana lista los códigos ya existentes. Un sistema es el parámetro de texto `Classification.<system>`, de modo que los códigos aparecen en Propiedades y en las tablas.
4. Comparación de versiones: `DF` ([[cmd:data.compare]]): una lista de diferencias; [[cmd:view.diff]] las muestra en 3D.
5. Pregunta "por qué es así": `WY` ([[cmd:mod.explain]]) enumera en frases sencillas lo que sujeta al elemento seleccionado: su nivel, a qué están unidos su parte superior y su base, uniones, reglas, huecos, anclaje, grupo, fase y advertencias.
6. Los resultados son útiles para la emisión: [[topic:export]].

## keys
- `CK` comprobar, `CF` clasificar, `DF` comparar, `WY` explicar
- `Ctrl+Alt+I` - panel de comprobaciones

## tips
- Los conjuntos de reglas se guardan en un archivo y se pueden aplicar a distintos proyectos.
- Para correcciones masivas de los hallazgos usa [[topic:query_bulk]].
- Las advertencias del modelo son un panel aparte: [[topic:warnings]].
