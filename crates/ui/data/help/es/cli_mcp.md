# Línea de comandos y agentes de IA (MCP)
@tags línea de comandos, CLI, ddc, lotes, MCP, agente de IA, token, terminal, command line, batch
@context ai.mcp_settings
@commands ai.mcp_settings ai.mcp_confirm ai.mcp_revoke
@see ai_assistant export scripts files_projects

El programa `ddc` trabaja con archivos de modelo sin ventana, y el servidor MCP permite que un agente de IA de este equipo use las herramientas del asistente en borradores de su modelo.

## steps
1. En un terminal, `ddc info <archivo>` muestra el número de elementos por categoría, los niveles y los avisos de importación.
2. `ddc open <archivo> --export xlsx <salida>` escribe exportaciones (ifc, xlsx, csv, stl, obj, step, 3mf, svg y más). El archivo de entrada nunca se sobrescribe, y una salida existente se conserva salvo que añada `--force`.
3. `ddc batch jobs.json` ejecuta una lista de trabajos independientes; un trabajo fallido no detiene a los demás. `ddc tool list` muestra las herramientas del asistente y `ddc tool <nombre>` ejecuta una sobre una copia del proyecto ([[topic:ai_assistant]]).
4. Para que un agente de IA se conecte, abra [[cmd:ai.mcp_settings]] («Conectar agente de IA»), active «Permitir que se conecten agentes de IA» y elija un puerto (1024-65535).
5. Copie el token, o «Copiar configuración del agente de IA», en el agente. El token se muestra una sola vez.
6. El agente trabaja en borradores: cada lote se comprueba primero, es un solo paso de deshacer, y el modelo cambia solo cuando usted pulsa Aplicar. Solo se pueden conectar programas de este equipo.

## keys
- `--json` - un documento JSON en la salida estándar; `--quiet` - sin líneas de progreso
- `--force` - reemplazar un archivo de salida existente
- Códigos de salida: 0 todo hecho, 1 hecho en parte, 2 nada hecho o argumentos incorrectos

## tips
- «Token nuevo» desconecta de inmediato a los agentes conectados; [[cmd:ai.mcp_revoke]] retira el acceso.
- Con [[cmd:ai.mcp_confirm]] los planes de los agentes de IA esperan su confirmación en el panel. «Aplicar en borradores sin preguntar» deja pasar un cambio erróneo antes de que lo vea y termina con la sesión.
- `ddc ai "<petición>" --profile <nombre>` ejecuta el asistente sin ventana. La clave se lee de `DDC_AI_KEY` o del almacén de claves del sistema.
- Una lista corta de herramientas le cuesta al agente menos tokens: la dirección `/mcp?tools=core` (o `ddc mcp stdio --core`) muestra diez herramientas; `find_tools`, `read_tool` y `use_tool` llegan a todas las demás y `docs_lookup` busca en las guías de modelado.
- Si un agente no se conecta, pulse "Comprobar conexión" en [[cmd:ai.mcp_settings]] o ejecute `ddc mcp check`: prueba el servidor, el token, el protocolo inicial y una llamada a través de la ventana, e indica qué hacer. Un agente que inicia programas puede usar el comando `ddc mcp stdio`; lee por sí mismo el token vigente.
- `ddc render <archivo>` escribe un PNG del modelo sin ventana (`--plan <nivel>` para una planta). Trabaje por etapas: escribir, comprobar, renderizar, mirar la imagen, corregir.
- El editor del navegador no tiene servidor MCP ni línea de comandos ([[topic:web_editor]]).
