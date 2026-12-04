# Fontanería: tuberías y aparatos
@tags fontanería, agua, saneamiento, desagüe, tubería, aparato sanitario, pendiente, plumbing, drain, pipe
@commands mep.fixture mep.pipe mep.fitting mep.connect mep.system mep.route mep.check_system
@see mep mep_equipment mep_systems clash

Las redes de agua, saneamiento y desagüe se forman con aparatos, tuberías y accesorios, y después se agrupan en sistemas y se comprueban por si hay cortes.

## steps
1. Coloque los aparatos (sumideros, calentadores de agua y los demás aparatos de la biblioteca) con [[cmd:mep.fixture]]: elija un tipo y haga clic en un punto ([[topic:mep_equipment]]).
2. Tienda las tuberías con `PI` ([[cmd:mep.pipe]]): elija el tamaño, la cota y el sistema en la barra de opciones y haga clic en los puntos. La pendiente de los desagües sale de las cotas de los puntos.
3. Termine los codos y los cambios de diámetro con [[cmd:mep.fitting]] y conecte una tubería al conector de un aparato con `CN` ([[cmd:mep.connect]]).
4. Agrupe tuberías y aparatos en un sistema con `SY` ([[cmd:mep.system]]) o tienda un recorrido automáticamente con `RU` ([[cmd:mep.route]]).
5. Ejecute la comprobación de conectividad `CS` ([[cmd:mep.check_system]]): encuentra extremos sin conectar y tramos aislados. Corríjalos y vuelva a comprobar.
6. Compruebe las tuberías frente a la estructura: [[topic:clash]].

## keys
- `PI` - tubería, `CN` - conectar
- `SY` - sistema, `RU` - recorrido automático, `CS` - comprobación
- `Enter` - terminar un tramo, `Esc` - salir

## tips
- Un tramo es un solo registro: selecciónelo para cambiar el tamaño en las propiedades.
- Los sistemas de agua y de saneamiento tienen sus propios grupos en el navegador del proyecto; úselos en tablas y filtros de visibilidad ([[topic:mep_systems]]).
- El recorrido automático evita los obstáculos, pero revise la geometría final en planta y en 3D.
- Los sistemas rotos aparecen en la lista de avisos ([[topic:warnings]]).
