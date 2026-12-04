# التصدير: IFC وglTF وSTL وOBJ وPDF وxlsx
@tags تصدير, IFC, glTF, PDF, xlsx, تبادل, export
@context data.export_ifc data.export_gltf
@commands data.export_ifc data.export_gltf data.export_pdf data.export_xlsx
@see printing xlsx_sync import_ifc

يُصدَّر النموذج إلى صيغ مفتوحة: IFC للتبادل بين أدوات BIM، وglTF للعرض والتصور، وPDF/SVG للوحات، و`.xlsx` للجداول.

## steps
1. IFC: `IF` ([[cmd:data.export_ifc]]) - اختر الإصدار والنطاق (المشروع كاملًا أو التحديد).
2. glTF: `XG` ([[cmd:data.export_gltf]]) - النموذج كاملًا بكل المستويات، مع معرّفات العناصر وخصائصها في إضافات العقد. ويُصدَّر أيضًا ما هو مخفي أو مقطوع في عرض 3D.
   STL: `XS` ([[cmd:data.export_stl]]) وOBJ: `XO` ([[cmd:data.export_obj]]) - النموذج كاملًا أو التحديد، بالأمتار أو المليمترات. يكتب OBJ ملف `.mtl` بجانبه، ومجموعة لكل عنصر باسم معرّفه.
3. اللوحات إلى PDF/SVG: `XP` ([[cmd:data.export_pdf]]) - [[topic:printing]].
4. جدول بيانات: القائمة "ملف > تصدير إلى XLSX..." وقائمة جدول الكميات "تصدير .xlsx" - [[topic:xlsx_sync]].
5. اختر اسم ملف في مربع الحفظ؛ يعرض سطر الحالة النتيجة.
6. للتحقق افتح النتيجة في عارض خارجي أو استورِدها مجددًا ([[topic:import_ifc]]).

## keys
- `XP` - PDF/SVG

## tips
- شغّل فحص التحذيرات قبل التسليم: [[topic:warnings]].
- تُصدَّر الجدران والفتحات والأرضيات والغرف والجدران الستائرية كفئات IFC أصلية.
