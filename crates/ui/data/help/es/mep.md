# Instalaciones MEP: trazados
@tags conducto, tubería, bandeja portacables, canalización, accesorio, MEP, duct, pipe, cable tray, conduit, fitting
@context mep.duct mep.pipe mep.tray mep.conduit mep.fitting ctx.mep.fitting mep.connect sel:mep
@commands mep.duct mep.pipe mep.tray mep.conduit mep.fitting mep.connect ctx.mep.fitting
@see mep_equipment mep_systems clash

Los trazados son conductos, tuberías, bandejas portacables y canalizaciones. Se construyen en 3D a partir de puntos con cotas; las uniones y los codos se completan con accesorios.

## steps
1. Conducto `DT` ([[cmd:mep.duct]]), tubería `PI` ([[cmd:mep.pipe]]), bandeja `CT` ([[cmd:mep.tray]]).
2. Elige un tamaño, una cota y un sistema en la barra de opciones; haz clic en los puntos del trazado.
3. `Enter` termina el trazado como un solo registro; los accesorios en los codos los añade el modelo.
4. Canalización, accesorios manuales y conexión de un trazado a un equipo: [[cmd:mep.conduit]], [[cmd:mep.fitting]], [[cmd:mep.connect]].
5. Los tamaños se cambian en las propiedades.
6. Agrupación en un sistema y comprobación de conectividad: [[topic:mep_systems]].

## keys
- `DT` conducto, `PI` tubería, `CT` bandeja
- `Enter` - terminar, `Esc` - salir

## tips
- En un tramo seleccionado, [[cmd:ctx.mep.fitting]] ("Insertar accesorio") coloca una transición a otro tamaño a cierta distancia del inicio del tramo, o un tapón en un extremo abierto. La red comprueba que el accesorio encaje; un paso de deshacer.
- Comprueba las intersecciones con la estructura: [[topic:clash]].
- Los trazados se muestran en planta y en 3D.
- Equipos y terminales: [[topic:mep_equipment]].
