# Archivos y proyectos
@tags archivo, proyecto, nuevo, abrir, purgar, file, project, new, open, purge
@context file.new file.open file.save file.save_as mgr.project_info mgr.purge
@commands file.new file.open file.save file.save_as mgr.project_info mgr.purge
@see autosave import_ifc export

Un proyecto es un único archivo de base de datos. Aquí están las operaciones principales con archivos y los comandos de mantenimiento del proyecto.

## steps
1. La pantalla de inicio ofrece "Nuevo modelo" (empezar con un muro), "Abrir..." e "Importar" y una lista de archivos recientes. `Ctrl+O` ([[cmd:file.open]]) y el menú "Archivo > Importar..." abren la ventana "Importar": `.ifc` / `.ifczip`, `.dxf` / `.dwg`, `.pdf`, `.xlsx`, `.rvt` / `.rfa`.
2. Guarda con `Ctrl+S` ([[cmd:file.save]]); `Ctrl+Shift+S` ([[cmd:file.save_as]]) guarda con otro nombre. Las instantáneas del autoguardado protegen el trabajo entre guardados: [[topic:autosave]].
3. Información del proyecto (nombre, dirección, cliente, organización, firmas, fase): [[cmd:mgr.project_info]].
4. Limpieza: [[cmd:mgr.purge]] (`PU`) elimina los tipos y familias sin usar; un solo deshacer los recupera.
5. Para intercambiar con otros programas: [[topic:export]]; para archivos ajenos: [[topic:import_ifc]], [[topic:import_rvt]].

## keys
- `Ctrl+O` - abrir / importar
- `Ctrl+Z` - deshacer

## tips
- Un proyecto es un único archivo de base de datos; guarda las copias por separado.
- La casa de ejemplo: [[cmd:help.sample]].
