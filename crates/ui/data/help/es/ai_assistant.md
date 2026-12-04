# Asistente de IA
@tags IA, AI, asistente, explicar, preguntar, sugerencias, assistant
@context ai.ask ai.panel ai.explain ai.fix
@commands ai.ask ai.panel ai.settings ai.what_sent ai.audit ai.explain ai.fix mod.explain
@see warnings checks_compare command_palette

El asistente de IA realiza tareas a partir de una descripción, explica la selección y propone correcciones para los resultados de las comprobaciones. Cada acción se muestra de antemano y se deshace como de costumbre.

## steps
1. Pulsa `Ctrl+J` ([[cmd:ai.ask]]) y describe la tarea con tus propias palabras: "coloca una puerta en cada habitación".
2. La primera vez, conecta un modelo ([[cmd:ai.settings]]): local o en la nube. La clave se guarda en el almacén seguro del sistema; para una dirección en la nube el proyecto pide consentimiento.
3. El asistente muestra un plan: cuántos elementos se crean, modifican y eliminan. Pasa el cursor sobre un elemento para verlo en planta y en 3D; desmarca lo que no quieras.
4. `Ctrl+Enter` aplica lo marcado; el botón Rechazar descarta el plan.
5. Selecciona un elemento y ejecuta `AE` ([[cmd:ai.explain]]): el asistente explica qué es y de dónde provienen sus dimensiones.
6. Tras las comprobaciones ejecuta `AF` ([[cmd:ai.fix]]): correcciones sugeridas para cada observación.
7. Lo aplicado es una sola entrada del historial: `Ctrl+Z` la deshace.
8. Una explicación geométrica precisa sin IA: `WY` ([[cmd:mod.explain]]).

## keys
- `Ctrl+J` - preguntar / hacer
- `AE` - explicar la selección, `AF` - correcciones
- `Ctrl+Z` - deshacer

## tips
- Sé concreto: categoría, nivel, valor.
- Verifica siempre el resultado en 3D o en planta.
- Las sugerencias no se aplican sin tu confirmación.
- [[cmd:ai.what_sent]] muestra las solicitudes tal como se enviaron.
