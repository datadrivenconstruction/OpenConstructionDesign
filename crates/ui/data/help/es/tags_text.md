# Etiquetas, texto, directrices, numeración
@tags etiqueta, texto, directriz, numeración, anotación, tag, leader, numbering, annotation
@context ann.tag ann.tag_all ann.text ann.number ann.leader
@commands ann.tag ann.tag_all ann.text ann.number ann.leader
@see dimensions rooms_areas schedules

Las anotaciones rotulan elementos en una vista: una etiqueta lee parámetros del elemento (tipo, número, área), el texto se escribe a mano, una directriz señala un elemento.

## steps
1. Etiquetar un elemento: `TG` ([[cmd:ann.tag]]): haz clic en una puerta, ventana, muro o habitación; una etiqueta se puede arrastrar por su cabeza, `Delete` la elimina.
2. Etiquetar todo: `TA` ([[cmd:ann.tag_all]]): elige las categorías; el cuadro de diálogo muestra cuántas etiquetas se añadirán.
3. Numeración: `NU` ([[cmd:ann.number]]): cada clic pone el siguiente número (+1) en el elemento; un clic es un paso de deshacer.
4. Texto libre (`TX`, [[cmd:ann.text]]) y directrices (`LD`, [[cmd:ann.leader]]): haz clic en la posición y escribe varias líneas directamente en la vista; `Ctrl+Enter` o un clic fuera del recuadro lo acepta. Un segundo clic en el texto seleccionado reabre la edición.
5. El texto de la etiqueta proviene de los parámetros: cámbialos en las propiedades y la etiqueta se actualiza.

## keys
- `TG` etiqueta, `TA` etiquetar todo, `NU` numeración
- `Delete` - eliminar la etiqueta bajo el cursor, `Esc` - salir

## tips
- Una etiqueta con un número vacío muestra "?".
- Las etiquetas pertenecen a una vista: en otra planta hay que colocarlas por separado.
