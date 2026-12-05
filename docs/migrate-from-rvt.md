# Moving a project from `.rvt` files

This page is for teams who model in a family-based BIM tool that saves `.rvt` projects and
`.rfa` families, and want to continue in OpenConstructionDesign (OCD). It maps the concepts you
know to the ones here and lists the ways to bring existing work across.

## What to expect

- Geometry, levels, element categories, types, properties and quantities come across through
  IFC. Parametric behaviour of families (formulas, constraints, nested families) does not travel
  in IFC: types arrive with their values, and you rebuild the parameters you need to drive.
- Views, sheets, schedules and annotation do not travel in IFC. Rebuild them here; plans,
  sections and schedules are quick to make from the model.
- Keep the source files. Re-importing a newer IFC of the same source updates the elements
  instead of duplicating them, so you can move step by step.

## Concepts

| In a `.rvt` project | In OCD | Notes |
|---|---|---|
| Project file | One `.ddc` file | An SQLite database with a versioned format; older files always open ([formats](user/formats.md)). |
| Family (`.rfa`) | Component family in the model | Families live inside the project: **Manage → Family editor**, **Library / Load family**. See [families](user/families.md). |
| Family type | Type of a component, wall, floor, roof or member | Change a type parameter and every instance follows. |
| System families (walls, floors, roofs) | Wall, floor and roof types with layers | Layers carry material and thickness; the core and wrapping are set per type. |
| Instance and type parameters | Instance and type parameters | Shown in **Properties** (**Ctrl+Alt+P**) and in schedules. |
| Shared and project parameters | **Manage → Project parameters** | Assigned per category; exported as property sets in IFC. |
| Formulas and constraints in a family | Family parameters and edit constraints | **Manage → Family parameters**; dimension locks, equal and alignment constraints in the model. |
| Worksets | Linked models, merge and locks | There are no worksets. Link the other disciplines' IFC files (**Manage → Add link…**), combine a colleague's copy of the project with **Data → Merge with a colleague's file…**, and lock parameter values or pin elements to protect them. |
| Phases and phase filters | **Manage → Phases** | Elements carry a created and a demolished phase; views show a phase. |
| Design options | **Manage → Design options** | Option sets with a primary option. |
| Groups | Groups | **Modify → Place group / Edit group**. |
| Views (plans, sections, elevations, 3D) | Views | **View** tab: plans per level, **Section**, **Compass elevations**, **3D view** (**Ctrl+3**). |
| View templates, filters, object styles | View templates, view filters, object styles | **View → View template**; visibility and graphics per view. |
| Sheets and title blocks | Sheets | **View → New sheet**; place plans, sections and schedules at scale. PDF and SVG output with real line weights. |
| Schedules and quantities | **Manage → Project schedules** | Rows per element or type with any parameter; quantities are computed from the geometry. |
| Tags, dimensions, text, detail items | Annotation | **Annotate** tab, including **Tag all untagged**. |
| Linked models | Linked models | Link IFC files (or `.rvt` through a bridge) for reference; they stay read-only. |
| Coordinates (project base, survey point) | **Manage → Coordinates and georeference** | Set before importing so linked files line up. |

## Import paths

### IFC (recommended)

1. In the source tool, export IFC4 (Reference View or Design Transfer View) or IFC2X3
   Coordination View 2.0. Export base quantities, property sets and classifications, and use
   one IFC file per model.
2. Open the IFC file here with **Ctrl+O**. Walls, floors, roofs, openings, stairs, railings,
   columns, beams and MEP runs become native elements where they are recognised; the rest
   comes in as meshes with all their properties.
3. Check the result: `ddc info project.ifc` lists element counts by category and import
   warnings without opening a window. Compare the counts with the source.
4. Save as `.ddc`. When the source changes, open the newer IFC again: elements are updated by
   their IFC identifiers instead of duplicated.

### DWG and DXF

**Manage → Import DWG/DXF** places a drawing as an underlay on a level or converts it into
model elements. Use it for site plans, details and drawings that were never modelled. Walls
can be traced from an underlay.

### Families (`.rfa`) through IFC

`.rfa` files are not read directly. Place the family in a small project in the source tool,
export that project to IFC and open it here. Each type arrives with its geometry and parameter
values. Then:

1. Select the imported element and use **Modify → Make family** to turn it into a component family.
2. Add the parameters that should drive it (**Manage → Family parameters**) and make types
   for the sizes you use.
3. Keep frequently used families in the library so other projects can load them.

### `.rvt` through a bridge

`.rvt` files can be opened through an optional, separately distributed bridge module that
speaks the published [bridge protocol](plugins/BRIDGE_PROTOCOL.md). Without a bridge, use IFC.

## Checklist for the first project

- Set units, levels and coordinates before the first import.
- Import one discipline at a time, check the counts and save.
- Rebuild the type parameters you need to drive; keep the rest as imported values.
- Recreate view templates first, then views, then sheets.
- Keep an IFC export of each milestone for long-term storage.
