# Ajustes y plano de trabajo
@tags ajuste, ortogonal, plano de trabajo, referencia a objetos, snap, ortho, work plane, osnap
@context mgr.snaps mgr.workplane
@commands mgr.snaps mgr.workplane
@see navigation_2d modify walls

Los ajustes atraen el cursor a puntos característicos: extremos, puntos medios, intersecciones, rejillas de ejes. El plano de trabajo define dónde se colocan los puntos en 3D.

## steps
1. Los ajustes están activados hasta que los desactivas con `F3` ([[cmd:view.snap_toggle]]): extremo, punto medio, intersección, perpendicular, eje y cara de muro, eje de rejilla, plano de referencia, punto más cercano en una línea de referencia subyacente, ángulos en pasos de 45 grados desde el último punto, la cuadrícula.
2. Al dibujar, junto al cursor aparecen un símbolo y una etiqueta del ajuste; los extremos y las intersecciones tienen prioridad sobre la cuadrícula.
3. `Tab` recorre los candidatos (eje, cara interior, cara exterior de un muro).
4. `WP` ([[cmd:mgr.workplane]]) muestra dónde van ahora los puntos 3D y mueve el plano de trabajo: a un nivel con un desfase, a un plano de referencia, a una cara que elijas o por tres puntos. "Volver al nivel activo" restablece el valor por defecto.

## keys
- `Tab` - siguiente candidato
- `F3` - ajustes activados o desactivados
- `WP` - plano de trabajo

## tips
- Los ajustes también funcionan con las líneas de las referencias subyacentes.
- El zoom afecta al radio de ajuste: acércate para elegir con más precisión.
- Un número escrito siempre prevalece sobre un ajuste.
