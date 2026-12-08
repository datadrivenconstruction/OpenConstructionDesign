# Unidades e introducción de longitudes
@tags unidades, métrico, imperial, pies, pulgadas, entrada, units, metric, feet, inches, input
@context mgr.units
@commands mgr.units mgr.settings
@see dimensions walls xlsx_sync

Las unidades definen cómo se muestran e introducen las longitudes, áreas y ángulos. Se admiten los sistemas métrico e imperial; puedes escribir en cualquiera de ellos, independientemente del elegido.

## steps
1. `UN` ([[cmd:mgr.units]]) abre el cuadro de unidades del proyecto: elige métrico o imperial y mira un ejemplo de longitud, área y volumen; Aceptar lo aplica a todo el proyecto como un solo paso de deshacer, y Cancelar o Esc no cambian nada. La precisión sigue en Configuración.
2. Escribe las longitudes en la entrada del cursor sin seleccionar un campo: `3500`, `3.5m`, `350cm`, `12'6"`.
3. Las longitudes escritas admiten un sufijo de unidad; un desplazamiento relativo desde el último punto es `@dx;dy`. Las expresiones como `3000+150` no se evalúan.
4. Un número sin unidad se interpreta en unidades del proyecto.
5. En las tablas de planificación y en `.xlsx` la unidad se puede indicar en el encabezado de la columna ([[topic:xlsx_sync]]).
6. La visualización sigue el sistema elegido en todas partes: la línea de estado, las cotas y el panel de propiedades.

## keys
- Los dígitos y `. , ' " @` van directamente a la línea de entrada
- `Enter` - aplicar el número, `Esc` - borrar
- `Backspace` - borrar un carácter

## tips
- Escribe los números directamente mientras dibujas: `WA`, clic, `3500`, `Enter`.
- Las letras de unidad (`m`, `cm`, `ft`) solo se aceptan después de un número.
- Cambiar las unidades no cambia el modelo, solo la visualización.
