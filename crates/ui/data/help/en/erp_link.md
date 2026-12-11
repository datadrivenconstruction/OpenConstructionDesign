# ERP link
@tags ERP, revision, publish, send, check, link, package
@context erp.panel erp.check
@commands erp.panel erp.check
@see export files_projects web_editor

The ERP page of the right dock shows what is ready for the ERP, what is missing, what changed since the last send and what would be sent. Prices and works exist only in the ERP.

## steps
1. Open the page: [[cmd:erp.panel]] (`Ctrl+Alt+E`) or the ERP tab of the right dock.
2. Check the model: [[cmd:erp.check]] or "Check the model". The check works on a copy; nothing is changed and nothing is sent. A small model is checked when the page opens, a bigger one when you press the button.
3. Read the list "n of m elements are ready". Each element names what it lacks: quantity, material or classification. "Show" selects the element, "Show what is not ready" selects them all, "Fix" corrects an error and one undo takes it back.
4. "Changed since the last send" lists the added, changed and removed elements against the last package kept on this computer.
5. To connect, open the project from the ERP or open the `.ddclink` file you downloaded there. The editor asks first and keeps the access key in the system key store.
6. "Review before sending" shows exactly what goes: the list of elements with quantities and materials, the model file with its 3D geometry, and the changes since the last revision with your note. Nothing is sent until you press Send and confirm.
7. Publishing takes three presses: the ERP button of the right dock, "Review before sending" and Send. If the model was not checked yet, or changed since, Review checks it first and opens the list when the check is clean.
8. Under the project name the page shows the last revision: waiting for acceptance, accepted or rejected, when and by whom it was sent, when it was decided and the comment of the ERP. "Check status" asks the ERP again; nothing is sent and the lock is not touched. The ERP names the decider by an account id only, so the editor shows no name for it.

## keys
- `Ctrl+Alt+E` - the ERP page

## tips
- An element keeps its identity in every revision, so the ERP knows it again.
- Selecting elements in the ERP selects them here and frames them; the status line says how many were found and how many are not in this model. Selecting here shows their estimate lines in the ERP; a selection without model elements (views, notes) says so.
- To send, take the project for editing; if another user takes it, your changes stay saved on this computer.
- While connected, the editor tells the ERP every 2 minutes that you are editing. Disconnecting or closing the program releases the project.
- The link belongs to this project only. Opening another project ends it, and Save as makes a copy without a link.
- Sending works in the desktop program with an ERP connection; other builds can check only. `ddc publish` writes a revision package from the command line ([[topic:cli_mcp]]).
