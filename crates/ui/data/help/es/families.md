# Familias, tipos y biblioteca
@tags familia, tipo, biblioteca, .rfa, gestor de tipos, family, type, library, type manager
@context mgr.library mgr.load mgr.types mod.change_type
@commands mgr.library mgr.load mgr.types mgr.params mod.change_type
@see components parameters wall_layers

Una familia es una plantilla de elemento; un tipo es su conjunto de dimensiones y parámetros. La biblioteca almacena las familias; en el proyecto solo se cargan las necesarias.

## steps
1. Abre [[cmd:mgr.library]]: la "Biblioteca de componentes": un campo de búsqueda y las familias por categoría (mobiliario, puertas, ventanas, fontanería, iluminación, equipamiento...).
2. Elige allí una familia; las familias `.rfa` de archivos se leen mediante el módulo `.rvt` / `.rfa` instalado ([[topic:import_rvt]]).
3. Gestiona los tipos en [[cmd:mgr.types]] (`TY`): crear, duplicar, renombrar, editar parámetros.
4. Los parámetros de tipo se editan en la ventana de parámetros ([[cmd:mgr.params]], `PA`); todas las instancias del tipo se actualizan a la vez.
5. Para cambiar el tipo de la selección pulsa `CY` ([[cmd:mod.change_type]]): una operación, un `Ctrl+Z`.
6. Elimina los tipos sin usar con [[cmd:mgr.purge]] (`PU`): [[topic:files_projects]].

## keys
- `TY` - gestor de tipos
- `PA` - parámetros de familia
- `CY` - cambiar tipo
- `Ctrl+Z` - deshacer

## tips
- El editor de parámetros escribe solo valores de tipo; las fórmulas y los valores por defecto dentro de la familia no se modifican aquí.
- Las capas de muros y losas y las secciones de armadura también son tipos: [[topic:wall_layers]].
- Parámetros compartidos en todo el proyecto: [[topic:parameters]].
