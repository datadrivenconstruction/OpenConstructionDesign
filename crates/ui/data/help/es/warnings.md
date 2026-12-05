# Advertencias y comprobaciones
@tags advertencias, errores, comprobaciones, problemas, estado, warnings, errors, checks, issues, status
@context view.warnings mgr.warnings panel.issues
@commands view.warnings mgr.warnings panel.issues data.check
@see checks_compare clash import_ifc

El editor no te abruma con cuadros de diálogo modales: los problemas se recopilan en la ventana de advertencias, y la barra de estado muestra el total: ✓, ⚠ N o ✖ N.

## steps
1. Haz clic en el contador de comprobaciones de la barra de estado o abre [[cmd:view.warnings]] (`WG`).
2. La lista está agrupada por tipo: habitaciones sin cerrar, vinculaciones huérfanas, advertencias de importación, etc.
3. Haz clic en una entrada: se selecciona el elemento problemático y la vista salta hasta él.
4. Corrige la causa; la entrada desaparece tras el recálculo.
5. Antes de emitir, asegúrate de que el contador esté a cero o de que las observaciones sean deliberadas.

## keys
- `WG` - ventana de advertencias
- `Esc` - cerrar la ventana

## tips
- Cada mensaje dice qué ocurrió, por qué y qué hacer.
- El flujo de mensajes de la línea de comandos muestra los eventos recientes ("Creados 4 muros, unidas 3 esquinas").
- Advertencias de importación de IFC y `.rvt`: [[topic:import_ifc]].
