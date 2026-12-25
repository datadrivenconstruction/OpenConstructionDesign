# Sección sobre una cara y caja girada
@tags sección, plano de corte, cara, caja de sección, girar, invertir
@context view.section_face view.section_flip
@commands view.section_face view.section_flip view.section_box
@see section_box sections_elevations measuring_3d

Se puede colocar un plano de sección sobre cualquier cara del modelo y girar la caja de sección alrededor del eje vertical.

## steps
1. Abra 3D, ejecute [[cmd:view.section_face]] y haga clic en una cara. El corte queda sobre esa cara.
2. Arrastre la flecha o escriba el desfase en las unidades del proyecto para mover el plano.
3. Gire el plano con el tirador redondo o escriba el ángulo.
4. Corte el otro lado con [[cmd:view.section_flip]].
5. Para una caja, actívela con [[cmd:view.section_box]] y escriba su giro.

## keys
- `Esc` - cancelar la selección de cara
- `Ctrl+Z` - deshacer el último cambio del corte

## tips
- Los cortes se rellenan y rayan según el material. Los elementos que no se pueden rellenar se cuentan y se pueden seleccionar.
- Una vista guardada conserva el plano y el giro. Las versiones anteriores a 2.1.1 muestran solo la caja.
