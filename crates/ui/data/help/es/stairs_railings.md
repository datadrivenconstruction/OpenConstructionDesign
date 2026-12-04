# Escaleras, barandillas, rampas
@tags escalera, barandilla, pasamanos, rampa, stair, railing, handrail, ramp
@context arch.stair arch.railing arch.ramp
@commands arch.stair arch.railing arch.ramp
@see levels floors openings_shafts

Una escalera conecta dos niveles; las barandillas se construyen a lo largo de un tramo y un rellano; una rampa es una superficie inclinada con una pendiente dada.

## steps
1. Escribe `ST` ([[cmd:arch.stair]]), haz clic en el inicio del tramo y luego en su final; la vista previa muestra "N contrahuellas de M".
2. En la barra de opciones define los niveles de base y de remate, el ancho y la línea de alineación (centro / izquierda / derecha); "Barandilla automática" construye la barandilla en ambos bordes en el mismo paso.
3. El número de contrahuellas se calcula a partir de la altura entre los niveles; la huella es de 0,28 m.
4. Una barandilla independiente: `RL` ([[cmd:arch.railing]]): haz clic en los puntos del recorrido y pulsa `Enter`, o usa "Elegir anfitrión" y haz clic en una escalera.
5. Rampa: `RA` ([[cmd:arch.ramp]]).
6. Corta un hueco en la losa sobre la escalera con un patinillo `SH` ([[topic:openings_shafts]]).

## keys
- `ST` - escalera, `RL` - barandilla
- `Enter` - terminar el recorrido de la barandilla, `Esc` - salir

## tips
- Crea primero los niveles: una escalera conecta dos niveles existentes ([[topic:levels]]).
