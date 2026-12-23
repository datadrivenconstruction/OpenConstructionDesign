# Electricidad: dispositivos y circuitos
@tags electricidad, circuito, cuadro, interruptor automático, cable, caída de tensión, carga, intensidad admisible, electrical, circuit
@context mep.circuits
@commands mep.circuits mep.device mep.light mep.tray mep.conduit mep.connect
@see mep mep_equipment mep_systems

Los dispositivos eléctricos y las luminarias se colocan como componentes y tienen conectores; las bandejas y los tubos llevan los recorridos. El editor de circuitos enumera los circuitos de cada cuadro con sus cargas, secciones de cable y comprobaciones de reglas.

## steps
1. Coloque dispositivos y luminarias: [[cmd:mep.device]], [[cmd:mep.light]] ([[topic:mep_equipment]]).
2. Tienda bandejas y tubos: [[cmd:mep.tray]], [[cmd:mep.conduit]] ([[topic:mep]]). Conecte un recorrido al conector de un dispositivo con `CN` ([[cmd:mep.connect]]).
3. Cree los circuitos en un cuadro y abra después [[cmd:mep.circuits]] («Circuitos»).
4. Para cada circuito indique el tipo (fuerza o alumbrado), los polos, la tensión, el conductor (cobre o aluminio), el tipo de carga, el factor de potencia, el método de instalación, la temperatura ambiente, el número de circuitos del grupo, el interruptor, la sección del cable y el límite de caída de tensión.
5. «Dimensionar automáticamente» elige la sección del cable. Si ninguna sirve, lo indica: divida el circuito.
6. Lea la comprobación de reglas: corriente de carga frente al interruptor (EL-BRK-01), interruptor frente a la intensidad admisible reducida del cable (EL-BRK-02), calibre normalizado del interruptor (EL-BRK-03), sección mínima (EL-CAB-01) y caída de tensión (EL-DRP-01). Después pulse Aplicar o Revertir.

## keys
- `CN` - conectar un recorrido a un conector
- `Esc` - salir de un comando

## tips
- Tres polos toman la tensión compuesta de 400 V. El factor de potencia es mayor que 0 y como máximo 1, la temperatura va de -40 a 100 C.
- Un cable enterrado se calcula en suelo seco a 0,7 m de profundidad, y la temperatura es la del terreno.
- Una bandeja se calcula como bandeja cerrada, lo que da las corrientes menores y más seguras.
- La carga de un dispositivo se puede fijar por conector; «Valor de la familia» devuelve el valor de la familia.
- Las corrientes de los cables salen del modelo térmico propio del programa, redondeadas hacia abajo. Un ingeniero eléctrico debe confirmarlas; no son una justificación según IEC o DIN. Los valores propios se pueden escribir en Reglas del país, Valores de normas de pago, y entonces sustituyen al modelo. No incluye tubos dentro de aislamiento térmico, sol directo ni armónicos; en esos casos el cable admite menos.
- Los circuitos generados se dimensionan para los circuitos que comparten su bandeja o tubo, o van muy próximos, por lo que sus secciones pueden ser mayores que las de un cable solo. Cada circuito se toma a la intensidad nominal de su interruptor y los vecinos a su intensidad de cálculo con el calor de su propia sección; los factores de agrupamiento guardados en el proyecto cuentan en su lugar los circuitos. Solo se ven los cables con trazado; para los demás indique "Circuitos en el grupo". Un ingeniero eléctrico debe confirmar el resultado.
