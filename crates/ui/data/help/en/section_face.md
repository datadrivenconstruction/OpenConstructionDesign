# Section on a face and turned box
@tags section, cut plane, face, section box, turn, flip
@context view.section_face view.section_flip
@commands view.section_face view.section_flip view.section_box
@see section_box sections_elevations measuring_3d

A section plane can be laid on any face of the model, and the section box can be turned about the vertical axis.

## steps
1. Open 3D and run [[cmd:view.section_face]], then click a face. The cut lies on that face.
2. Pull the arrow or type the offset in project units to move the plane.
3. Turn the plane with the round handle or type the angle.
4. Cut away the other side with [[cmd:view.section_flip]].
5. For a box, switch it on with [[cmd:view.section_box]] and type the box turn.

## keys
- `Esc` - cancel picking a face
- `Ctrl+Z` - undo the last change of the cut

## tips
- Cuts are filled and hatched by material. Elements that cannot be filled are counted and can be selected.
- A saved view keeps the plane and the turn. Versions before 2.1.1 show only the box.
