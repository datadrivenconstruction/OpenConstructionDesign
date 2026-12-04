# Componentes: mobiliario y equipamiento
@tags componente, mobiliario, equipamiento, familia, aparato, component, furniture, equipment, family, fixture
@context arch.component sel:comp
@commands arch.component mod.change_type mgr.library
@see families doors_windows

Un componente es un elemento colocable de la biblioteca: mobiliario, aparatos sanitarios, equipamiento. Puede apoyarse en una losa o en un muro (incluso reflejado).

## steps
1. Escribe `CM` ([[cmd:arch.component]]).
2. Elige la familia y el tipo en el panel de opciones ([[topic:families]]).
3. Sitúa el cursor sobre el punto de destino: la vista previa muestra la geometría final.
4. `Space` gira el componente 90 grados; `Tab` cambia los ajustes (muro, losa, rejilla de ejes).
5. Haz clic para colocar; el comando sigue activo: continúa colocando, `Esc` sale. Un componente necesita una familia en la biblioteca; de lo contrario, la herramienta lo indica.
6. Un componente seleccionado tiene tiradores de giro y de desplazamiento; cambia el tipo con `CY` ([[cmd:mod.change_type]]).

## keys
- `CM` - componente
- `Space` - girar 90 grados
- `Tab` - ajuste, `Esc` - salir
- `CY` - cambiar tipo

## tips
- Los componentes pertenecen a la categoría "Componentes" de las consultas y de la tabla de planificación.
- ¿No encuentras lo que necesitas? Carga una familia en la biblioteca ([[cmd:mgr.library]]).
