# Equipos y aparatos
@tags equipo, aparato, luminaria, toma, terminal de aire, equipment, fixture, light, outlet, air terminal
@context mep.equipment mep.terminal mep.fixture mep.device mep.light
@commands mep.equipment mep.terminal mep.fixture mep.device mep.light mep.connect
@see mep mep_systems components

Los dispositivos se colocan como componentes, pero tienen conectores a los que se unen los trazados.

## steps
1. Equipo: `ME` ([[cmd:mep.equipment]]): se coloca como un componente ([[topic:components]]).
2. Terminales de aire, aparatos sanitarios, dispositivos eléctricos y luminarias: [[cmd:mep.terminal]], [[cmd:mep.fixture]], [[cmd:mep.device]], [[cmd:mep.light]].
3. Elige un tipo en la barra de opciones, haz clic en la posición; `Space` gira 90 grados.
4. Conexión de un trazado a un conector de un dispositivo: `CN` ([[cmd:mep.connect]]).
5. Agrupa todo en un sistema: [[topic:mep_systems]].

## keys
- `ME` - equipo
- `Space` - girar 90 grados

## tips
- Las familias nuevas se cargan mediante la biblioteca ([[topic:families]]).
