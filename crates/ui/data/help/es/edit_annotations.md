# Editar cotas y etiquetas a mano
@tags cota, etiqueta, directriz, marca de nivel, alinear, mover texto
@commands ann.dim ann.tag ann.spot_elev edit.undo
@see dimensions tags_text snaps

Las cotas, etiquetas y marcas de nivel colocadas por el programa se pueden mover a mano en el modo de selección.

## steps
1. Pulse una etiqueta para seleccionarla y arrastre su cabeza; aparece una directriz al salir del elemento. El pinzamiento del codo quiebra la directriz.
2. `Shift` añade etiquetas a la selección; se mueven juntas y se pueden alinear desde el menú.
3. Una cota creada con [[cmd:ann.dim]]: arrastre su texto o su línea. El menú cambia el lado, añade o quita un punto y borra un tramo.
4. Las marcas de nivel se mueven igual y desde el menú vuelven al lugar automático.
5. Cada cambio es un paso: [[cmd:edit.undo]] lo deshace.

## keys
- clic derecho o `Shift+F10` - menú
- `Shift` + clic - añadir a la selección
- `Esc` - cancelar

## tips
- Un proyecto con una cota editada a mano necesita la versión 2.1.1 o posterior.
