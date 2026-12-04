# Editor en el navegador
@tags navegador, web, WebAssembly, WebGL, solo vista, ERP, browser, view only
@see erp_link files_projects cli_mcp

El editor también funciona en una pestaña del navegador. Es el mismo programa que en el escritorio, así que el modelo, el registro de cambios, las comprobaciones, los generadores y la importación y exportación de IFC funcionan igual.

## steps
1. Abra el editor desde la sección Diseño del ERP ([[topic:erp_link]]) o desde la página que lo aloja. No hay que instalar nada.
2. Trabaje como en el escritorio. El proyecto `.ddc` es el mismo archivo y se mantiene en la memoria de la página.
3. Copiar y pegar funcionan dentro del editor; no se usa el portapapeles del sistema.
4. En dispositivos táctiles y pantallas pequeñas el editor se abre solo para ver. Añada `?edit` o `?view` a la dirección para forzar la edición o solo la vista.
5. Las operaciones largas se ejecutan de una vez, porque una página no tiene hilos: espere a que terminen.

## keys
- `?empty` - empezar sin la casa de ejemplo
- `?webgpu` - dibujar con WebGPU donde el navegador lo tenga (si no, WebGL2)
- `?view` y `?edit` - forzar solo vista o edición

## tips
- No están en el navegador: los scripts Lua, los diálogos de archivo y las asociaciones de archivo del sistema, la carpeta de autoguardado y la recuperación tras un fallo, la búsqueda de actualizaciones, los conversores de formatos cerrados y las claves de IA locales.
- Las peticiones de IA pasan por la página anfitriona, así que las claves nunca llegan al navegador. Aquí no hay servidor MCP ni línea de comandos ([[topic:cli_mcp]]).
- En el modo solo vista la propia base de datos rechaza toda escritura.
