# Importación de IFC
@tags IFC, IFCZIP, importar, intercambio, BIM, import, exchange
@commands file.open mgr.links data.export_ifc
@see import_rvt export linked_models

IFC es un formato de intercambio abierto. El editor lee IFC2X3, IFC4X1/X2/X3 y archivos IFCZIP. Cualquier producto con geometría se convierte en un elemento nativo o en una malla editable.

## steps
1. Abre el archivo con `Ctrl+O` ([[cmd:file.open]]) o "Archivo > Importar..." y elige `.ifc` o `.ifczip`.
2. Todo el archivo se importa de una vez como una sola operación (un `Ctrl+Z` la elimina); el informe de la ventana "Importar" lista lo que se ha creado.
3. El informe cuenta niveles, muros, huecos, losas, habitaciones, rejillas de ejes, muros cortina y componentes; los tipos que no se transfirieron se listan como "no transferido: tipo xN".
4. Si el archivo no tiene niveles, se crea un nivel por defecto. En esta compilación, una nueva importación no actualiza los elementos.
5. Revisa el informe y la ventana de advertencias ([[topic:warnings]]).
6. Para mantener un IFC como fondo de solo lectura, añádelo como modelo vinculado: [[topic:linked_models]].

## keys
- `Ctrl+O` - abrir / importar

## tips
- Exportación a IFC: [[topic:export]].
