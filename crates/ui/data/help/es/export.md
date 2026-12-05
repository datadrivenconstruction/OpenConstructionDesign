# Exportación: IFC, glTF, STL, OBJ, PDF, xlsx
@tags exportar, exportación, IFC, glTF, PDF, xlsx, intercambio, export, exchange
@context data.export_ifc data.export_gltf
@commands data.export_ifc data.export_gltf data.export_pdf data.export_xlsx
@see printing xlsx_sync import_ifc

El modelo se exporta a formatos abiertos: IFC para el intercambio entre herramientas BIM, glTF para visualización y presentación, PDF/SVG para hojas, `.xlsx` para tablas de planificación.

## steps
1. IFC: `IF` ([[cmd:data.export_ifc]]): elige la versión y el alcance (todo el proyecto o la selección).
2. glTF: `XG` ([[cmd:data.export_gltf]]): todo el modelo, todos los niveles, con identificadores y propiedades de los elementos en los extras de los nodos. Lo que está oculto o cortado en la vista 3D también se exporta.
   STL: `XS` ([[cmd:data.export_stl]]) y OBJ: `XO` ([[cmd:data.export_obj]]): todo el modelo o la selección, en metros o milímetros. OBJ escribe un archivo `.mtl` a su lado, un grupo por elemento con el nombre de su identificador.
3. Hojas a PDF/SVG: `XP` ([[cmd:data.export_pdf]]): [[topic:printing]].
4. Hoja de cálculo: menú "Archivo > Exportar a XLSX..." y el menú de la tabla de planificación "Exportar .xlsx": [[topic:xlsx_sync]].
5. Elige un nombre de archivo en el cuadro de diálogo de guardado; la línea de estado informa del resultado.
6. Para verificar, abre el resultado en un visor de terceros o impórtalo de nuevo ([[topic:import_ifc]]).

## keys
- `XP` - PDF/SVG

## tips
- Ejecuta la comprobación de advertencias antes de entregar: [[topic:warnings]].
- Los muros, huecos, losas, habitaciones y muros cortina se exportan como clases IFC nativas.
