# Medir en 3D
@tags medir, distancia, ángulo, área, volumen, radio, coordenadas
@commands mod.measure view.3d
@see dimensions snaps units

La herramienta de medición funciona en cualquier cuerpo visible en 3D. Un valor puede quedar en el modelo como medición guardada.

## steps
1. Inicie la herramienta con `MS` ([[cmd:mod.measure]]) y elija el modo en la pequeña barra.
2. Distancia: haga clic en dos puntos. La marca muestra la referencia, `Tab` pasa a la siguiente.
3. Separación, ángulo, área y volumen: haga clic en caras planas o en un cuerpo.
4. Las coordenadas de punto dan X, Y y la altura sobre el nivel cero; una parte redonda da radio y diámetro.
5. Haga clic en un valor guardado para seleccionarlo y copiarlo. La lista acerca, borra y copia como tabla.

## keys
- mantener `Q` - valor rápido sin guardar
- `Tab` - siguiente referencia
- `Del` - borrar la medición seleccionada
- `Esc` - cancelar

## tips
- Un valor marcado «no sigue a los elementos» se queda donde se midió cuando cambia el modelo.
- No hay referencia a puntos ocultos ni a categorías ocultas o transparentes.
