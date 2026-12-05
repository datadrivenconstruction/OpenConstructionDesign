# Autoguardado y recuperación
@tags autoguardado, recuperación, guardar, fallo, copia de seguridad, autosave, recovery, crash, backup
@context mgr.autosave
@commands mgr.autosave file.save file.save_as app.history
@see undo_history files_projects

El proyecto se almacena en una base de datos SQLite y cada operación se registra en el diario. El autoguardado fija el estado periódicamente; tras un fallo, el editor ofrece restaurar tu trabajo.

## steps
1. Abre `AU` ([[cmd:mgr.autosave]]): la ventana tiene autoguardado activado/desactivado, el intervalo, "Tras N cambios" (0 - solo por tiempo), cuántas instantáneas conservar, la carpeta, "Recordar guardar" e "Instantánea ahora".
2. `Ctrl+S` ([[cmd:file.save]]) guarda el archivo del proyecto; `Ctrl+Shift+S` ([[cmd:file.save_as]]) lo guarda con otro nombre. Antes de un paso arriesgado también puedes pulsar "Instantánea ahora" en la ventana de autoguardado.
3. La barra de estado muestra el estado del autoguardado: "Guardado 12:04", "Autoguardando...", "Sin cambios", "Autoguardado desactivado", o una advertencia si la escritura falló; haz clic en ella para abrir la configuración.
4. Tras una salida anómala, el siguiente inicio muestra el cuadro de diálogo "Recuperación" con la instantánea más reciente: archivo, hora de la instantánea, tamaño.
5. Elige "Restaurar", "Abrir original" o "Comparar" (filas añadidas, eliminadas y modificadas por tabla). Una instantánea dañada se omite.

## keys
- `AU` - configuración del autoguardado

## tips
- Las instantáneas se escriben en segundo plano y no bloquean el editor.
- Antes de una edición masiva arriesgada pulsa "Instantánea ahora".
