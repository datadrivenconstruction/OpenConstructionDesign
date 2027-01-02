# Interactive commands and the API

Generated from `crates/ai/data/ui_coverage.tsv` by `crates/ai/tests/ui_coverage.rs`;
edit the table, then run that test with `DDC_BLESS_COVERAGE=1`.
Every interactive command is one row below, with one of these kinds.

| Kind | Meaning |
|---|---|
| api | an API tool does the same |
| view | UI-only: changes the view or the display, not the model |
| nav | UI-only: moves around the project: views, levels, tabs |
| dialog | UI-only: opens a window; its edits are their own commands |
| select | UI-only: changes the selection, which the API names by reference instead |
| file | UI-only: opens, saves or exchanges files on the person's disk |
| session | UI-only: drives the editor session: tool state, undo, chat, panels |
| clipboard | UI-only: the system clipboard, which the API replaces with copy_elements |
| attest | UI-only: a person's own check: only a human marks values the assistant set as verified |
| gap | edits the model, no API form yet |

| Command | Kind | API tool or model call | Note |
|---|---|---|---|
| `ai.apply` | session |  | applies AI draft as one undo step |
| `ai.ask` | session |  | sends prompt to AI chat |
| `ai.audit` | dialog |  | opens AI audit window |
| `ai.cancel` | session |  | cancels running AI request |
| `ai.consent.grant` | session |  | lets the project send to the active AI connection |
| `ai.explain` | session |  | asks AI to explain selection |
| `ai.family_similar` | dialog |  | opens the library to describe a family like the selected one |
| `ai.fix` | session |  | asks AI to propose a fix draft |
| `ai.home` | session |  | opens the AI home, resolved to ai.ask |
| `ai.limits.large` | session |  | AI turn limits of the project: large |
| `ai.limits.normal` | session |  | AI turn limits of the project: stock |
| `ai.limits.unlimited` | session |  | AI turn limits of the project: none |
| `ai.mcp_confirm` | session |  | confirms external MCP client access |
| `ai.mcp_revoke` | session |  | revokes MCP client access |
| `ai.mcp_settings` | dialog |  | opens MCP settings |
| `ai.mode_build` | session |  | AI panel in build mode |
| `ai.mode_chat` | session |  | AI panel in chat mode |
| `ai.mode_review` | session |  | AI panel in review mode |
| `ai.next_change` | nav |  | jumps to next change in draft |
| `ai.panel` | dialog |  | toggles AI panel |
| `ai.receipt_undo` | session |  | undoes last AI receipt |
| `ai.reject` | session |  | discards AI draft |
| `ai.settings` | dialog |  | opens AI settings |
| `ai.show_draft` | view |  | shows draft preview in scene |
| `ai.what_sent` | dialog |  | shows data sent to model |
| `ann.cloud` | api | `add_revision_cloud` | revision cloud annotation |
| `ann.detail` | api | `create_elements:anno` | detail region annotation |
| `ann.detail_line` | api | `create_elements:anno` | detail line annotation |
| `ann.dim` | api | `add_dims` | linear dimension tool |
| `ann.dim_angular` | api | `add_dims` | angular dimension tool |
| `ann.dim_auto` | api | `annotate_plans` | auto dimensions for walls |
| `ann.dim_chain` | api | `add_dims` | dimension chain from walls |
| `ann.dim_radial` | api | `add_dims` | radial dimension tool |
| `ann.leader` | api | `add_annotation` | leader annotation |
| `ann.legend` | dialog |  | opens legends window; edits inside via add_legend |
| `ann.measure_angle` | api | `measure_save:angle` | view measure tool; saves an angle |
| `ann.measure_area` | api | `measure_save:area` | view measure tool; saves an area |
| `ann.measure_distance` | api | `measure_save:distance` | view measure tool; saves a distance |
| `ann.measure_gap` | api | `measure_save:clear` | view measure tool; saves a clearance |
| `ann.number` | api | `elem_set:opening.mark` | assigns door/window numbers (rooms: elem_set room.number) |
| `ann.region` | api | `add_annotation` | filled region annotation |
| `ann.spot_coord` | api | `add_annotation` | spot coordinate annotation |
| `ann.spot_elev` | api | `add_annotation` | spot elevation annotation |
| `ann.tag` | api | `create_elements:dim.tag` | tags a door, window, room, wall or comp |
| `ann.tag_all` | api | `annotate_plans` | tags all elements by category |
| `ann.tag_types` | dialog |  | opens tag types window |
| `ann.text` | api | `add_annotation` | text note annotation |
| `app.ctx_tips` | session |  | toggles contextual tips |
| `app.feedback` | dialog |  | opens the feedback window |
| `app.find` | dialog |  | opens find bar |
| `app.help` | dialog |  | opens help |
| `app.history` | dialog |  | toggles command history panel |
| `app.hud` | view |  | toggles HUD overlay |
| `app.menu` | dialog |  | opens quick menu |
| `app.messages` | dialog |  | opens the list of messages of this session |
| `app.palette` | dialog |  | toggles command palette |
| `app.recent_bar` | view |  | toggles recent commands bar |
| `app.repeat` | session |  | repeats last command (meta) |
| `app.report` | dialog |  | opens report window |
| `app.show_log` | file |  | show the log in its folder |
| `app.tips` | session |  | reopens tips card |
| `app.where_is` | session |  | command locator |
| `arch.ceiling` | api | `create_elements:ceiling` | ceiling by loop |
| `arch.ceiling_opening` | api | `create_elements:host_opening` | ceiling opening by sketch |
| `arch.column` | api | `create_elements:column` | column placement |
| `arch.component` | api | `create_elements:comp` | component placement |
| `arch.curtain_wall` | api | `create_elements:curtain` | curtain wall by line |
| `arch.door` | api | `create_elements:door` | door on wall click |
| `arch.dormer` | api | `create_elements:host_opening` | dormer in roof by sketch |
| `arch.fascia` | api | `elem_set:roof.edges` | fascia sweep on roof edges (an edges row) |
| `arch.floor` | api | `create_elements:floor` | floor slab by loop |
| `arch.grid` | api | `create_elements:grid` | grid line by two points |
| `arch.grid_pick` | api | `create_elements:grid` | grids from underlay lines |
| `arch.grid_set` | api | `create_grids` | grid family dialog creates grids |
| `arch.gutter` | api | `elem_set:roof.edges` | gutter sweep on roof edges (an edges row) |
| `arch.level` | api | `create_level` | add/edit level |
| `arch.opening` | api | `create_elements:opening` | void opening in wall |
| `arch.railing` | api | `add_railing` | railing by path |
| `arch.ramp` | api | `add_ramp` | ramp by path |
| `arch.refplane` | api | `create_elements:ref_plane` | reference plane |
| `arch.roof` | api | `create_elements:roof` | roof by loop |
| `arch.roof_barrel` | api | `create_elements:roof.vault` | barrel roof: a vault with arcs, one call |
| `arch.roof_edges` | dialog |  | roof edge elements list/properties |
| `arch.roof_extrusion` | api | `create_elements:roof.vault` | roof by extrusion of a profile along a span |
| `arch.roof_gable` | api | `elem_set:roof.form` | applies gable preset to roof (form gable) |
| `arch.roof_gambrel` | api | `elem_set:roof.form` | applies gambrel preset to roof (form gambrel) |
| `arch.roof_hip` | api | `elem_set:roof.form` | applies hip preset to roof (form hip) |
| `arch.roof_join` | api | `elem_set:roof.join` | joins roof to target roof (join roof <id>) |
| `arch.roof_mansard` | api | `elem_set:roof.form` | applies mansard preset to roof (form mansard) |
| `arch.roof_opening` | api | `create_elements:host_opening` | roof opening by sketch |
| `arch.roof_shed` | api | `elem_set:roof.form` | applies shed preset to roof (form shed) |
| `arch.roof_taper` | api | `elem_set:slab.tapers` | tapered insulation on slab (a tapers row, drains included) |
| `arch.roof_unjoin` | api | `elem_set:roof.join` | unjoins roofs (join none) |
| `arch.room` | api | `create_elements:room` | room by point |
| `arch.room_auto` | api | `place_rooms` | places rooms in all closed loops |
| `arch.room_sep` | api | `create_elements:room_sep` | room separator line |
| `arch.section` | api | `create_section` | section view definition |
| `arch.shaft` | api | `create_elements:shaft` | shaft by loop |
| `arch.skylight` | api | `elem_set:roof.edges` | skylight on roof (an edges row) |
| `arch.soffit` | api | `elem_set:roof.edges` | soffit under roof (an edges row) |
| `arch.solid_blend` | api | `ops_propose:geometry.solid` | blend solid sketch |
| `arch.solid_extrusion` | api | `ops_propose:geometry.solid` | extrusion solid sketch |
| `arch.solid_revolve` | api | `ops_propose:geometry.solid` | revolve solid sketch |
| `arch.solid_sweep` | api | `ops_propose:geometry.solid` | sweep solid sketch |
| `arch.solid_swept_blend` | api | `ops_propose:geometry.solid` | swept blend solid sketch |
| `arch.stair` | api | `create_elements:stair` | stair by run (straight via API) |
| `arch.sweep_profiles` | dialog |  | sweep profile library window |
| `arch.void_blend` | api | `ops_propose:geometry.void` | blend void sketch |
| `arch.void_extrusion` | api | `ops_propose:geometry.void` | extrusion void sketch |
| `arch.void_revolve` | api | `ops_propose:geometry.void` | revolve void sketch |
| `arch.void_sweep` | api | `ops_propose:geometry.void` | sweep void sketch |
| `arch.void_swept_blend` | api | `ops_propose:geometry.void` | swept blend void sketch |
| `arch.wall` | api | `create_elements:wall` | wall polyline tool |
| `arch.wall_cornice` | api | `elem_set:wall.sweeps` | wall cornice sweep (a sweeps row) |
| `arch.wall_pick` | api | `underlay_trace` | walls from underlay lines |
| `arch.wall_reveal` | api | `elem_set:wall.sweeps` | wall reveal (a sweeps row) |
| `arch.wall_room` | api | `create_elements:wall` | four walls by rectangle |
| `arch.wall_sweep` | api | `elem_set:wall.sweeps` | wall sweep (a sweeps row) |
| `arch.window` | api | `create_elements:window` | window on wall click |
| `arch.zone` | api | `create_elements:zone` | zone from rooms |
| `browser.row_delete` | api | `delete_elements` | deletes level/view/element row |
| `browser.row_open` | nav |  | opens level/view/tab from browser |
| `browser.row_rename` | api | `rename_view` | rename a section or elevation row; level rows edit_level, type rows update_elements |
| `ctx.ceiling.clean_outline` | api | `clean_outline` | cleans ceiling outline after preview |
| `ctx.floor.clean_outline` | api | `clean_outline` | cleans slab outline after preview |
| `ctx.floor.link_accept` | api | `edit_boundary_links:accept_lost` | accepts lost boundary links |
| `ctx.floor.link_unlink` | api | `edit_boundary_links:unlink` | unlinks slab boundary edges |
| `ctx.floor.link_walls` | api | `edit_boundary_links:link_walls` | links existing slab edges to walls |
| `ctx.floor.shape` | api | `elem_set:slab.shape` | edits slab shape (vertex, point and line elevations, drain) |
| `ctx.floor.sketch` | api | `update_elements:floor` | edits slab boundary sketch |
| `ctx.mep.fitting` | api | `insert_mep_fitting` | transition or end cap on one run |
| `ctx.shaft.clean_outline` | api | `clean_outline` | cleans shaft outline after preview |
| `ctx.wall.attach` | api | `elem_set:wall.top` | attaches wall top to roof/level (top auto) |
| `ctx.wall.detach` | api | `elem_set:wall.top` | detaches wall top (top none) |
| `ctx.wall.profile` | api | `elem_set:wall.profile` | wall elevation profile dialog |
| `data.check` | api | `run_checks` | runs model checks, shows results |
| `data.clash` | api | `clash` | opens clash window |
| `data.clash_report` | dialog |  | opens clash window (report) |
| `data.classify` | api | `add_param:Classification.<system>` | classification codes: add_param then update_elements; text parameter Classification.<system> |
| `data.compare` | dialog |  | alias of data.compare_version |
| `data.compare_version` | dialog |  | opens version diff view |
| `data.coordination` | api | `list_clashes` | opens the coordination window over several models |
| `data.export_3mf` | file |  | exports 3MF file |
| `data.export_documents` | api | `write_documents` | saves the text documents as PDF |
| `data.export_dwg` | api | `export_dwg` | exports sheets as one DWG file |
| `data.export_gbxml` | api | `export_energy` | exports the energy model as gbXML |
| `data.export_gltf` | file |  | exports glTF file |
| `data.export_idf` | api | `export_energy` | exports the energy model as EnergyPlus IDF |
| `data.export_ifc` | api | `export_ifc` | exports IFC copy |
| `data.export_ifc2x3` | api | `deliver_project:ifc_schema=IFC2X3` | exports IFC2X3 file |
| `data.export_ifc4` | api | `deliver_project:ifc_schema=IFC4` | exports IFC4 file |
| `data.export_ifc4x3` | api | `deliver_project:ifc_schema=IFC4X3` | exports IFC4x3 file |
| `data.export_obj` | file |  | exports OBJ file with MTL |
| `data.export_pdf` | file |  | prints sheets to PDF |
| `data.export_render_scene` | file |  | exports glb of the visible 3D view with camera and sun for rendering programs |
| `data.export_render_scene_instanced` | file |  | exports glb of the visible 3D view with camera and sun for rendering programs, repeated parts as GPU instances |
| `data.export_step` | file |  | exports STEP file |
| `data.export_stl` | file |  | exports STL file |
| `data.export_xlsx` | api | `export_schedule` | exports XLSX book |
| `data.import_xlsx` | api | `update_elements` | applies XLSX edits to model |
| `data.issue_new` | api | `create_issue` | creates issue topic |
| `data.issues` | dialog |  | opens issues list |
| `data.merge_file` | api | `merge_copy` | merges another project file |
| `data.mesh_convert` | api | `convert_meshes` | meshes become native elements by the best fit that matches the category |
| `data.mesh_edit` | dialog |  | opens mesh edit window |
| `data.query` | dialog |  | query panel |
| `data.src_conflicts` | dialog |  | shows source conflicts window |
| `data.src_delta` | file |  | exports delta xlsx |
| `data.src_ifc` | file |  | exports IFC copy of source |
| `data.src_panel` | dialog |  | toggles source panel |
| `data.src_reimport` | api | `source_reimport` | reimports a source into the model as the Origin panel does |
| `data.sync_xlsx` | api | `update_elements` | syncs XLSX book into model |
| `data.table` | nav |  | switches dock to table layout |
| `drawing.to_detail` | api | `underlay_detail` | converts an underlay drawing to detail lines |
| `e3d.attach_base` | api | `elem_set:wall.base` | 3D pick; attaches wall base to a floor |
| `e3d.attach_top` | api | `elem_set:wall.top` | 3D pick; attaches wall top to a roof or floor |
| `e3d.beam` | api | `create_elements:beam` | 3D beam creation |
| `e3d.box` | view |  | 3D box tool |
| `e3d.column` | api | `create_elements:column` | 3D column creation |
| `e3d.cut` | api | `join_geometry:cut` | 3D pick; cuts one element by another |
| `e3d.duct` | api | `create_elements:mep` | 3D duct run |
| `e3d.floor` | api | `create_elements:floor` | 3D floor creation |
| `e3d.gizmo` | view |  | toggles transform gizmo |
| `e3d.join` | api | `join_geometry:join` | 3D pick; joins two elements |
| `e3d.measure` | view |  | 3D measure tool |
| `e3d.measure.angle` | api | `measure_save:angle` | 3D measure tool; saves an angle |
| `e3d.measure.area` | api | `measure_save:area` | 3D measure tool; saves an area |
| `e3d.measure.chain` | view |  | 3D point chain; shows lengths, writes nothing |
| `e3d.measure.distance` | api | `measure_save:distance` | 3D measure tool; saves a distance |
| `e3d.measure.gap` | api | `measure_save:clear` | 3D measure tool; saves a clearance |
| `e3d.measure.slope` | api | `measure_save:slope` | 3D measure tool; saves a slope |
| `e3d.measure.volume` | api | `measure_save:volume` | 3D measure tool; saves a volume |
| `e3d.pipe` | api | `create_elements:mep` | 3D pipe run |
| `e3d.roof` | api | `create_elements:roof` | 3D roof by sketch or picked walls |
| `e3d.snap` | view |  | toggles 3D snaps |
| `e3d.tray` | api | `create_elements:mep` | 3D cable tray run |
| `e3d.unjoin` | api | `join_geometry:unjoin` | 3D pick; unjoins two elements |
| `e3d.wall` | api | `create_elements:wall` | 3D wall creation |
| `e3d.wp_face` | view |  | work plane from face |
| `e3d.wp_level` | view |  | work plane at level |
| `e3d.wp_pick` | view |  | work plane from 3 points |
| `e3d.wp_ref` | view |  | cycle 3D work plane over ref planes |
| `edit.copy` | clipboard |  | copy selection to clipboard |
| `edit.copy_params` | clipboard |  | copy wall/opening params to clip |
| `edit.cut` | api | `delete_elements` | clip copy then delete selection |
| `edit.find_replace` | api | `replace_text` | dialog; confirm replaces text in model |
| `edit.flip_facing` | api | `flip_openings` | flip opening facing side |
| `edit.flip_hand` | api | `flip_openings` | flip opening hand |
| `edit.paste` | api | `paste_elements` | paste clipboard elements at cursor |
| `edit.paste_aligned` | api | `paste_elements` | paste in same position |
| `edit.paste_levels` | api | `paste_elements` | paste to selected levels |
| `edit.paste_params` | api | `update_elements:wall` | apply copied wall/opening params |
| `edit.redo` | session |  | redo history |
| `edit.select_all` | select |  | select all visible |
| `edit.select_left` | select |  | select the walls the last edit left with an open joint |
| `edit.undo` | session |  | undo history |
| `elem.panel_select_wall` | select |  | selects host wall of curtain panel |
| `erp.changes` | view |  | colours the changed elements of the picked ERP revision |
| `erp.check` | view |  | checks a copy of the model, shows what is ready for the ERP |
| `erp.connect` | dialog |  | link file or the known ERP project; asks before anything is contacted |
| `erp.disconnect` | session |  | ends the ERP connection and gives the project back |
| `erp.get` | nav |  | page of the ERP program in the browser |
| `erp.last` | view |  | state of the last revision in the ERP |
| `erp.open` | nav |  | page of the project in the ERP in the browser |
| `erp.open_element` | nav |  | page of the selected element in the ERP in the browser |
| `erp.panel` | view |  | ERP page of the right dock |
| `erp.review` | dialog |  | list of what goes to the ERP; a person confirms the send |
| `erp.revisions` | view |  | reads the revisions of the ERP project |
| `erp.status` | view |  | reads the work status from the ERP |
| `file.deliver` | api | `deliver_project` | delivery package window; writes the files |
| `file.design_values` | dialog |  | opens the Design values window: the person answers for these numbers and enters them from their own source; tools use them |
| `file.ifc_replace_original` | file |  | toggle save-over-original target |
| `file.import` | file |  | pick file, import as new project |
| `file.import_again` | file |  | rebuild project from changed source |
| `file.import_review` | dialog |  | opens import report |
| `file.new` | file |  | new project |
| `file.open` | file |  | open project |
| `file.open_kept` | file |  | open kept build |
| `file.publish_pdf` | file |  | alias data.export_pdf; prints sheets to PDF |
| `file.review_kept` | file |  | lists versions set aside before saves; the person removes them from the disk |
| `file.save` | file |  | save project |
| `file.save_as` | file |  | save as |
| `file.save_copy` | file |  | save copy |
| `file.save_ifc` | api | `export_ifc` | export IFC |
| `file.save_ifc_as` | api | `export_ifc` | export IFC as |
| `file.show_kept` | file |  | show the kept version in its folder |
| `file.versions` | dialog |  | opens version history |
| `gen.rules` | dialog |  | opens generation rules window; edits go through rule tools |
| `help.check_update` | session |  | check for update |
| `help.licenses` | session |  | licenses window |
| `help.reference` | session |  | toggle reference dock |
| `help.sample` | api | `open_sample` | opens sample project |
| `help.shortcuts` | session |  | shortcut sheet |
| `help.tutorial` | session |  | start tour |
| `help.whats_new` | session |  | news window |
| `keys.undo_import` | session |  | undo key import |
| `mass.blend` | api | `ops_propose:geometry.mass` | mass tool; pick then commit |
| `mass.chamfer` | api | `edit_mass:chamfer` | mass tool; pick then commit |
| `mass.curtain_by_face` | api | `edit_mass:curtain` | mass tool; pick then commit |
| `mass.cut` | api | `join_geometry:cut` | mass tool; pick then commit |
| `mass.draft` | api | `edit_mass:draft` | mass tool; draft angle on picked faces |
| `mass.extrude` | api | `ops_propose:geometry.mass` | mass tool; pick then commit |
| `mass.fillet` | api | `edit_mass:fillet` | mass tool; pick then commit |
| `mass.floors` | api | `edit_mass:floors` | mass tool; pick then commit |
| `mass.freeform` | api | `ops_propose:geometry.freeform` | freeform surface mass |
| `mass.intersect` | api | `ops_propose:geometry.boolean` | mass tool; pick then commit |
| `mass.join` | api | `join_geometry:join` | mass tool; pick then commit |
| `mass.offset` | api | `edit_mass:offset` | mass tool; pick then commit |
| `mass.paint` | api | `edit_mass:paint` | mass tool; pick then commit |
| `mass.panelize` | api | `ops_propose:geometry.panelize` | panels on a surface |
| `mass.push_pull` | api | `edit_mass:push_pull` | mass tool; pick then commit |
| `mass.push_region` | api | `edit_mass:push_region` | mass tool; push an outlined face region |
| `mass.revolve` | api | `ops_propose:geometry.mass` | mass tool; pick then commit |
| `mass.roof_by_face` | api | `edit_mass:roof` | mass tool; pick then commit |
| `mass.shell` | api | `edit_mass:shell` | mass tool; pick then commit |
| `mass.slab_by_face` | api | `edit_mass:slab` | mass tool; pick then commit |
| `mass.split_face` | api | `edit_mass:split_face` | mass tool; pick then commit |
| `mass.subtract` | api | `ops_propose:geometry.boolean` | mass tool; pick then commit |
| `mass.surface_shell` | api | `ops_propose:geometry.surface_shell` | shell from a surface |
| `mass.sweep` | api | `ops_propose:geometry.mass` | mass tool; pick then commit |
| `mass.swept_blend` | api | `ops_propose:geometry.mass` | mass tool; pick then commit |
| `mass.thicken` | api | `ops_propose:geometry.thicken` | thickens a surface |
| `mass.timeline_family` | api | `mass_to_family` | selected mass history as a component family |
| `mass.union` | api | `ops_propose:geometry.boolean` | mass tool; pick then commit |
| `mass.unjoin` | api | `join_geometry:unjoin` | mass tool; pick then commit |
| `mass.void` | api | `ops_propose:geometry.void` | mass tool; pick then commit |
| `mass.wall_by_face` | api | `edit_mass:wall` | mass tool; pick then commit |
| `mep.browser` | dialog |  | MEP browser window |
| `mep.check_system` | dialog |  | system check window |
| `mep.circuits` | api | `edit_circuit` | circuit editor window; property edits |
| `mep.conduit` | api | `create_elements:mep` | draw conduit run |
| `mep.connect` | api | `elem_set:mep_run.link_end` | connect run end (link_start or link_end; a device port by the tool) |
| `mep.device` | api | `place_fixtures` | place device on run |
| `mep.disconnect` | api | `elem_set:mep_run.link_end` | disconnect run end (link_start or link_end open; a device port by the tool) |
| `mep.duct` | api | `create_elements:mep` | draw duct run |
| `mep.equipment` | api | `create_elements:comp` | place equipment component |
| `mep.fitting` | select |  | selects fittings touching selected runs |
| `mep.fixture` | api | `place_fixtures` | place fixture on run |
| `mep.light` | api | `place_fixtures` | place light on run |
| `mep.pipe` | api | `create_elements:mep` | draw pipe run |
| `mep.room_loads` | api | `room_loads` | room heating and cooling loads as room parameters |
| `mep.route` | api | `route_mep` | auto-route MEP network with sizing and variants |
| `mep.system` | dialog |  | system manager window |
| `mep.terminal` | api | `place_fixtures` | place air terminal or device with connectors |
| `mep.tray` | api | `create_elements:mep` | draw cable tray run |
| `mgr.autosave` | dialog |  | toggle autosave window |
| `mgr.autosave_show` | dialog |  | recovery window |
| `mgr.coords` | api | `set_georef` | project info / coordinates window; georeference edit |
| `mgr.design_options` | dialog |  | design options window |
| `mgr.family_editor` | dialog |  | opens family editor |
| `mgr.family_flex` | dialog |  | family flex window |
| `mgr.family_new` | dialog |  | new blank family doc in editor |
| `mgr.grid` | api | `create_grids` | grid draw tool |
| `mgr.import_cad` | file |  | opens CAD/project import window |
| `mgr.import_pdf` | dialog |  | opens the PDF underlay import form |
| `mgr.keymap` | dialog |  | key map window |
| `mgr.level` | api | `create_level` | level window; add or edit level |
| `mgr.level_delete` | api | `delete_level` | delete current level |
| `mgr.level_rename` | api | `edit_level` | rename/re-elevate current level |
| `mgr.library` | dialog |  | family library panel |
| `mgr.link_add` | dialog |  | opens links window |
| `mgr.link_reload` | view |  | reload linked models for display |
| `mgr.links` | dialog |  | links window |
| `mgr.load` | dialog |  | family library panel |
| `mgr.materials` | dialog |  | materials window |
| `mgr.mesh_cache` | file |  | builds mesh cache; elements unchanged |
| `mgr.object_styles` | dialog |  | object styles window |
| `mgr.open_big` | file |  | open big file in background |
| `mgr.params` | dialog |  | parameters panel |
| `mgr.phases` | dialog |  | phases window |
| `mgr.pointcloud` | dialog |  | opens the point cloud window (referenced scans, view settings) |
| `mgr.project_info` | dialog |  | project info window |
| `mgr.project_params` | dialog |  | project parameters window |
| `mgr.purge` | dialog |  | purge list dialog; purge_unused data_ui.rs:956 inside |
| `mgr.record` | session |  | record actions to script |
| `mgr.schedules` | dialog |  | schedules window |
| `mgr.scope` | dialog |  | work wanted window; the assistant uses scope_get, scope_set_intent, scope_set_fact |
| `mgr.scripts` | dialog |  | scripts window |
| `mgr.settings` | dialog |  | settings window |
| `mgr.snaps` | view |  | opens the snap settings |
| `mgr.types` | dialog |  | types browser |
| `mgr.units` | view |  | units dialog: display units, not model |
| `mgr.warnings` | dialog |  | warnings window (alias view.warnings) |
| `mgr.workplane` | view |  | work plane |
| `mod.align` | api | `align_line` | align wall to line |
| `mod.apply_hide` | view |  | make temp hide permanent in view |
| `mod.array` | api | `array_elements` | linear/radial array |
| `mod.change_host` | api | `elem_set:comp.host` | another wall, floor, ceiling or roof for a placed element (doors and windows: opening.wall) |
| `mod.change_type` | dialog |  | opens types browser |
| `mod.copy` | api | `copy_elements` | copy by vector |
| `mod.copy_clip` | clipboard |  | alias edit.copy |
| `mod.curtain_edit` | dialog |  | curtain panel editor window |
| `mod.cut` | api | `delete_elements` | alias edit.cut |
| `mod.cut_geom` | api | `join_geometry:cut` | alias mass.cut |
| `mod.delete` | api | `delete_elements` | delete selection |
| `mod.demolish` | api | `demolish_elements` | mark selection demolished in view phase |
| `mod.distribute` | api | `distribute_openings` | distribute openings along wall |
| `mod.divide` | api | `split_wall` | divide wall into equal parts (parts) |
| `mod.explain` | session |  | explain element |
| `mod.extend` | api | `extend_line` | extend wall to boundary |
| `mod.family_cancel` | session |  | cancel family edit in place |
| `mod.family_edit` | session |  | enter family edit in place; staged until finish |
| `mod.family_finish` | api | `load_family` | family_read, then load_family with the changed text; every instance updates |
| `mod.family_make` | api | `make_family` | selected instances and bodies become one family instance |
| `mod.group` | api | `edit_groups:create` | name dialog then creates group |
| `mod.group_add` | session |  | stages member for group edit |
| `mod.group_cancel` | session |  | cancel group edit |
| `mod.group_delete` | api | `edit_groups:delete` | dialog; deletes group definition |
| `mod.group_edit` | session |  | enter group edit; staged until finish |
| `mod.group_finish` | api | `edit_groups:members` | commit group member changes |
| `mod.group_place` | api | `edit_groups:place` | place group instance on click |
| `mod.group_remove` | session |  | stages member removal for group edit |
| `mod.group_select` | select |  | select all group members |
| `mod.hide` | view |  | temporary hide on screen |
| `mod.isolate` | view |  | temporary isolate on screen |
| `mod.join` | api | `join_elements` | join or unjoin toggle |
| `mod.match` | api | `match_properties` | match properties to targets |
| `mod.match_type` | api | `replace_type` | match type from source element |
| `mod.measure` | view |  | alias e3d.measure; measuring only |
| `mod.mirror` | api | `mirror_elements` | mirror about picked axis |
| `mod.mirror_draw` | api | `mirror_elements` | mirror about drawn axis |
| `mod.move` | api | `move_elements` | move by vector |
| `mod.offset` | api | `offset_wall` | offset wall |
| `mod.paste` | api | `paste_elements` | alias edit.paste |
| `mod.pin` | api | `pin_elements` | pin or unpin selection |
| `mod.reveal` | view |  | reset temp hide/isolate |
| `mod.rotate` | api | `rotate_elements` | rotate about point |
| `mod.scale` | api | `scale_elements` | scale about point |
| `mod.select_filter` | select |  | selection only |
| `mod.select_same_cat` | select |  | selection only |
| `mod.select_same_cat_project` | select |  | selection only |
| `mod.select_similar` | api | `select_similar` | same type in view or level |
| `mod.select_similar_project` | api | `select_similar` | same type in project (scope project) |
| `mod.split` | api | `split_wall` | split wall at point; slab by a cut line (at, to) |
| `mod.switch_join` | api | `join_elements` | switch wall join order |
| `mod.trim` | api | `trim_lines` | trim/extend walls to reference |
| `mod.ungroup` | api | `edit_groups:ungroup` | ungroup selected groups |
| `mod.unite` | api | `join_elements` | make wall pieces one wall |
| `mod.unjoin` | api | `join_elements` | unjoin selected elements |
| `mod.unpin` | api | `pin_elements` | unpin selected elements |
| `mod.wall_edit` | dialog |  | toggles wall edit panel |
| `panel.browser` | dialog |  | alias ui.panel.browser |
| `panel.issues` | dialog |  | toggle issues panel |
| `panel.properties` | dialog |  | alias ui.panel.props |
| `props.param_lock` | api | `set_value_source:lock` | toggle parameter lock |
| `props.verify_ai` | attest |  | mark AI-set values verified |
| `sel.connected` | select |  | select connected walls |
| `sel.invert` | select |  | invert selection |
| `sel.prev` | select |  | restore previous selection |
| `sel.run` | select |  | select wall run |
| `sel.set_save` | select |  | saves selection set in app state |
| `sel.sets` | select |  | selection sets list |
| `set.lang` | session |  | UI language |
| `set.theme` | session |  | UI theme |
| `site.boundary` | api | `edit_terrain:set_boundary` | set toposolid boundary |
| `site.contours` | view |  | toggle contour display |
| `site.edit_points` | api | `edit_terrain:add_points/move_points/delete_points` | edit toposolid points |
| `site.flatten` | api | `edit_terrain:flatten` | flatten toposolid region |
| `site.pad` | api | `elem_set:toposolid.pads` | add building pad (a pads row) |
| `site.properties` | dialog |  | opens site properties window |
| `site.smooth` | api | `edit_terrain:smooth` | smooth toposolid region |
| `site.subregion` | api | `elem_set:toposolid.regions` | add toposolid subregion (a regions row) |
| `site.survey_point` | api | `set_georef` | picks and types known points; the georeference they give is set_georef |
| `site.toposolid` | api | `create_terrain` | create toposolid from points |
| `site.toposolid_import` | api | `create_terrain` | import terrain file into toposolid |
| `sketch.link_loop` | api | `edit_boundary_links:link` | link sketch edges to wall loop |
| `sketch.link_repick` | api | `edit_boundary_links:link` | re-pick sketch edge link |
| `sketch.link_unlink` | api | `edit_boundary_links:unlink` | unlink hovered sketch edge |
| `str.analytical` | view |  | toggle analytical model display |
| `str.analytical_export` | file |  | export analytical JSON file |
| `str.at_grids` | api | `create_elements:column` | columns at grid intersections |
| `str.beam` | api | `create_elements:beam` | draw structural beam |
| `str.beam_system` | api | `create_elements:beam_system` | create beam system |
| `str.brace` | api | `create_elements:brace` | draw brace |
| `str.column` | api | `create_elements:column` | place structural column |
| `str.footing` | api | `create_elements:iso_footing` | place isolated footing |
| `str.footing_all` | api | `place_footings` | footings under all columns |
| `str.grid` | api | `create_elements:grid` | alias arch.grid; draw grid |
| `str.gridshell` | api | `ops_propose:geometry.gridshell` | gridshell on a surface |
| `str.level` | api | `create_level` | alias arch.level; add level |
| `str.modal_run` | api | `run_modal_analysis` | runs the modal solver on the derived analytical model and shows the shapes; the design is unchanged |
| `str.raft` | api | `place_foundation:raft` | create raft foundation |
| `str.rebar` | api | `create_elements:rebar_set` | add rebar via form |
| `str.rebar_delete` | api | `delete_elements` | delete rebar sets |
| `str.rebar_host` | session |  | starts the pick of another host for bar sets |
| `str.rebar_schedule` | dialog |  | opens rebar schedule window |
| `str.rebar_toggle` | view |  | show/hide rebar |
| `str.refplane` | api | `create_elements:ref_plane` | alias arch.refplane; reference plane |
| `str.slab` | api | `create_elements:floor` | structural slab from sketch |
| `str.slab_edge` | api | `elem_set:slab.edges` | slab edge sweep (an edges row) |
| `str.slab_opening` | api | `create_elements:host_opening` | opening in slab via sketch |
| `str.strip_footing` | api | `place_foundation:strip` | strip footing under walls |
| `str.truss` | api | `create_elements:truss` | create truss |
| `str.wall` | api | `create_elements:wall` | structural wall tool |
| `struct.beam_pick` | api | `create_elements:beam` | beams from picked linework |
| `ui.accent.azure` | view |  | switches the accent colour |
| `ui.accent.blue` | view |  | switches the accent colour |
| `ui.accent.graphite` | view |  | switches the accent colour |
| `ui.accent.green` | view |  | switches the accent colour |
| `ui.accent.orange` | view |  | switches the accent colour |
| `ui.accent.reset` | view |  | switches the accent colour |
| `ui.accent.rose` | view |  | switches the accent colour |
| `ui.accent.teal` | view |  | switches the accent colour |
| `ui.accent.violet` | view |  | switches the accent colour |
| `ui.ai.preview` | session |  | AI preview panel |
| `ui.ai.work` | session |  | AI work panel |
| `ui.appearance` | dialog |  | opens settings at the appearance page |
| `ui.bar.options` | view |  | show or hide the options bar |
| `ui.bar.status` | view |  | show or hide the status bar |
| `ui.clean_screen` | view |  | hide panels around the canvas |
| `ui.density.auto` | view |  | switches UI density |
| `ui.density.comfortable` | view |  | switches UI density |
| `ui.density.compact` | view |  | switches UI density |
| `ui.density.normal` | view |  | switches UI density |
| `ui.focus.ai` | view |  | arranges panels for one kind of work |
| `ui.focus.data` | view |  | arranges panels for one kind of work |
| `ui.focus.drawings` | view |  | arranges panels for one kind of work |
| `ui.focus.model` | view |  | arranges panels for one kind of work |
| `ui.font.inter` | view |  | switches the UI font |
| `ui.font.plex` | view |  | switches the UI font |
| `ui.font.system` | view |  | switches the UI font |
| `ui.icons.classic` | view |  | switches the icon style |
| `ui.icons.color` | view |  | switches the icon style |
| `ui.icons.duotone` | view |  | switches the icon style |
| `ui.icons.duotone_all` | view |  | switches the icon style |
| `ui.icons.filled` | view |  | switches the icon style |
| `ui.icons.filled_outline` | view |  | switches the icon style |
| `ui.icons.hierarchical` | view |  | switches the icon style |
| `ui.icons.isometric` | view |  | switches the icon style |
| `ui.icons.lines` | view |  | switches the icon style |
| `ui.icons.monoline` | view |  | switches the icon style |
| `ui.icons.outline` | view |  | switches the icon style |
| `ui.icons.outline_duotone` | view |  | switches the icon style |
| `ui.icons.ribbon` | view |  | switches the icon style |
| `ui.icons.solid` | view |  | switches the icon style |
| `ui.icons.studio` | view |  | switches the icon style |
| `ui.layout.back` | nav |  | layout history back |
| `ui.layout.mode.export` | file |  | writes the layout preset to a file |
| `ui.layout.mode.import` | file |  | reads a layout preset from a file |
| `ui.layout.mode.reset` | view |  | layout preset back to its default |
| `ui.layout.mode.save_as` | dialog |  | names the current layout as a preset |
| `ui.layout.next` | nav |  | next layout |
| `ui.layout.prev` | nav |  | previous layout |
| `ui.layout.set.1` | nav |  | switch to layout 1 |
| `ui.layout.set.2` | nav |  | switch to layout 2 |
| `ui.layout.set.3` | nav |  | switch to layout 3 |
| `ui.layout.set.4` | nav |  | switch to layout 4 |
| `ui.layout.set.5` | nav |  | switch to layout 5 |
| `ui.layout.settings` | dialog |  | opens settings window |
| `ui.look.classic` | view |  | switches the UI look |
| `ui.look.colour` | view |  | switches the UI look |
| `ui.look.contrast` | view |  | switches the UI look |
| `ui.look.engineer` | view |  | switches the UI look |
| `ui.look.focus` | view |  | switches the UI look |
| `ui.look.night` | view |  | switches the UI look |
| `ui.look.reset` | view |  | switches the UI look |
| `ui.look.studio` | view |  | switches the UI look |
| `ui.onboarding` | dialog |  | opens the first-run guide |
| `ui.pane.next` | nav |  | focus next pane |
| `ui.pane.prev` | nav |  | focus previous pane |
| `ui.panel.browser` | dialog |  | toggle browser panel |
| `ui.panel.fold.ai_chat` | session |  | collapse or expand the assistant panel |
| `ui.panel.fold.help` | session |  | collapse or expand the help panel |
| `ui.panel.fold.table` | session |  | collapse or expand the schedule table |
| `ui.panel.props` | dialog |  | toggle properties panel |
| `ui.panel.props_show` | dialog |  | opens or reveals the properties panel, never folds it |
| `ui.panels.reset` | session |  | reset panel layout |
| `ui.ribbon.full` | view |  | switches the ribbon style |
| `ui.ribbon.tabs` | view |  | switches the ribbon style |
| `ui.ribbon.toggle` | view |  | collapse or expand the ribbon |
| `ui.ribbon.toolbar` | view |  | switches the ribbon style |
| `ui.scale.reset` | view |  | UI scale back to default |
| `ui.scale_down` | session |  | UI scale down |
| `ui.scale_up` | session |  | UI scale up |
| `ui.start` | dialog |  | start screen |
| `ui.style.ai` | session |  | sets the panels and mouse for working with AI |
| `ui.style.bim` | session |  | sets the panels and mouse for BIM by hand |
| `ui.style.draft2d` | session |  | sets the panels and mouse for 2D drafting |
| `ui.style.own` | session |  | brings back the person's own panels and mouse |
| `ui.style.reset` | session |  | drops own changes of the current way of working |
| `ui.style.simple3d` | session |  | sets the panels and mouse for simple 3D |
| `ui.text.larger` | view |  | UI text size |
| `ui.text.reset` | view |  | UI text size |
| `ui.text.smaller` | view |  | UI text size |
| `ui.theme.auto` | view |  | switches light or dark theme |
| `ui.theme.dark` | view |  | switches light or dark theme |
| `ui.theme.light` | view |  | switches light or dark theme |
| `view.3d` | nav |  | switch to 3D view |
| `view.assembly_sheet` | api | `create_views` | assembly sheet of the selection; action assembly |
| `view.axes_full` | view |  | full axes in plan HUD |
| `view.back` | nav |  | back to the place before in the view in work |
| `view.close` | nav |  | close view |
| `view.detail_level` | api | `set_view_props` | per-view detail level |
| `view.diff` | dialog |  | alias data.compare_version |
| `view.drafting_new` | api | `create_views` | new drafting view |
| `view.drafting_open` | dialog |  | drafting views manager |
| `view.drawing_set` | api | `create_drawing_set` | drawing set window; creates the sheets |
| `view.dwg_layers` | dialog |  | opens DWG layers window |
| `view.elevation` | api | `create_views:elevations` | create compass elevations |
| `view.filters` | dialog |  | opens view filters window |
| `view.gfx_auto` | view |  | graphics performance level |
| `view.gfx_balanced` | view |  | graphics performance level |
| `view.gfx_lite` | view |  | graphics performance level |
| `view.gfx_quality` | view |  | graphics performance level |
| `view.gfx_speed` | view |  | graphics performance level |
| `view.goto` | nav |  | go to view |
| `view.grid_toggle` | view |  | toggle plan grid |
| `view.hide_cat` | api | `set_view_visibility` | hide category in view graphics |
| `view.hide_cat_3d` | view |  | temporary 3D category hide |
| `view.home_3d` | nav |  | 3D home camera |
| `view.isolate_cat_3d` | view |  | temporary 3D category isolate |
| `view.issue_revision` | dialog |  | opens revision issue window |
| `view.level_3d` | nav |  | 3D level filter |
| `view.level_down` | nav |  | step level down |
| `view.level_up` | nav |  | step level up |
| `view.maximize` | nav |  | maximize pane |
| `view.next` | nav |  | next view |
| `view.orbit_auto` | nav |  | camera orbits the model by itself, toggle |
| `view.orbit_center` | nav |  | orbit drag turns about the model centre, toggle |
| `view.ortho_toggle` | view |  | toggle ortho |
| `view.pane_max` | nav |  | maximize the active pane |
| `view.panes` | nav |  | split the view area into panes |
| `view.perf_stats` | view |  | performance stats overlay |
| `view.place` | dialog |  | opens place-on-sheet dialog |
| `view.place_legend` | dialog |  | opens place dialog on legend |
| `view.place_sheet_list` | api | `create_views` | place sheet list on sheet |
| `view.plan` | nav |  | switch to plan |
| `view.plan_here` | nav |  | switch to plan |
| `view.plan_sheets` | api | `create_drawing_set` | plan sheets for all levels; the drawing set with plans only |
| `view.print_sheets` | dialog |  | opens print window |
| `view.projection` | view |  | ortho/perspective camera |
| `view.range` | dialog |  | opens view range window |
| `view.reveal_3d` | view |  | clear temporary hide |
| `view.save_3d` | api | `save_view3d` | save named 3D view |
| `view.schedule` | nav |  | switch to data layout |
| `view.schedule.close` | nav |  | hides the table, back to the view before it |
| `view.section` | api | `create_section` | draw section view |
| `view.section_box` | view |  | toggle 3D section box |
| `view.section_box_fit` | view |  | fit section box |
| `view.section_caps` | view |  | toggle section caps |
| `view.section_face` | view |  | lay the section plane on a clicked face |
| `view.section_flip` | view |  | flip the side the section plane cuts |
| `view.section_here` | nav |  | section view at the cursor |
| `view.section_plane` | view |  | toggle temporary 3D section plane |
| `view.services_3d` | view |  | services solid in system colours, the rest a ghost, toggle |
| `view.sheet` | dialog |  | opens new sheet dialog |
| `view.sheet_duplicate` | api | `create_views:duplicate_sheet` | duplicate active sheet with views |
| `view.sheet_duplicate_title` | api | `create_views:duplicate_sheet` | duplicate sheet without views |
| `view.sheet_numbers` | dialog |  | opens sheet numbers window |
| `view.sheet_set` | dialog |  | sheet sets window |
| `view.sheets_for_levels` | api | `create_views` | create plan sheets per level; action level_sheets |
| `view.snap_toggle` | view |  | toggle snaps |
| `view.style` | view |  | cycle visual style |
| `view.style_consistent` | view |  | visual style |
| `view.style_hidden` | view |  | visual style |
| `view.style_realistic` | view |  | visual style |
| `view.style_shaded` | view |  | visual style |
| `view.style_shaded_plain` | view |  | visual style |
| `view.style_wireframe` | view |  | visual style |
| `view.style_xray` | view |  | visual style |
| `view.sync_sel` | select |  | syncs the selection across views |
| `view.tabs` | nav |  | view tabs |
| `view.template` | dialog |  | opens view template window |
| `view.thin_lines` | view |  | thin lines toggle, app state |
| `view.tile` | nav |  | tiles the open views |
| `view.ui` | dialog |  | alias ui.layout.settings |
| `view.underlay` | view |  | toggle underlay display |
| `view.vg_3d` | dialog |  | 3D visibility panel |
| `view.walk` | nav |  | walk camera mode |
| `view.warnings` | dialog |  | toggle warnings panel |
| `view.zoom_fit` | nav |  | zoom to fit |
| `view.zoom_in` | nav |  | zoom in |
| `view.zoom_out` | nav |  | zoom out |
| `view.zoom_sel` | nav |  | alias view.zoom_sel_3d |
| `view.zoom_sel_3d` | nav |  | zoom to selection |
| `view3d.share` | dialog |  | opens the Share picture window; ddc --screenshot paints the same view |
| `wall_types.library` | dialog |  | wall type library window |
| `wall_types.swap` | dialog |  | wall type swap dialog |
| `xlsx.undo_apply` | session |  | undo last XLSX apply |
