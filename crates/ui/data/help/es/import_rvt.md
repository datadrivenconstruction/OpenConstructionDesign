# Importación de .rvt y .rfa
@tags rvt, rfa, importar, abrir, herramientas BIM profesionales, import, open, pro BIM tools
@commands file.open mgr.links mgr.purge
@see import_ifc linked_models big_files

Los archivos `.rvt` (modelo) y `.rfa` (familia) se abren mediante la ventana "Importar" con el módulo firmado `.rvt` / `.rfa`, que se distribuye por separado. Si el módulo no está instalado, la ventana lo indica y el formato sigue sin estar disponible.

## steps
1. Elige Abrir (`Ctrl+O`, [[cmd:file.open]]) y selecciona un archivo `.rvt`.
2. La ventana "Importar" muestra si el módulo está disponible (".rvt/.rfa - disponible" o el motivo por el que no lo está).
3. La carga se ejecuta en segundo plano: la interfaz sigue siendo utilizable; la barra de progreso y el botón "Cancelar" están en la ventana "Importar". Solo se ejecuta una importación a la vez.
4. Inspecciona el resultado en 3D y compáralo con el original. Los problemas se recopilan en la ventana de advertencias ([[topic:warnings]]).
5. Guarda el resultado como archivo de proyecto con `Ctrl+Shift+S` ([[cmd:file.save_as]]); el autoguardado protege tu trabajo entretanto ([[topic:autosave]]).
6. Las familias `.rfa` las lee el mismo módulo y aparecen en la biblioteca: [[topic:families]].

## keys
- `Ctrl+O` - abrir
- "Cancelar" en la ventana "Importar" detiene la carga

## tips
- El original también se puede adjuntar como modelo vinculado ([[topic:linked_models]]).
- Para archivos grandes usa un cuadro de sección y aislamiento ([[topic:big_files]]).
- El contenido no compatible no se pierde en silencio: se lista en las advertencias.
