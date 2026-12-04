# سطح التضاريس
@tags تضاريس, طبوغرافيا, سطح, نقاط, منصة, خطوط كنتورية, toposolid, site
@context site.toposolid site.edit_points
@commands site.toposolid site.toposolid_import site.boundary site.subregion site.pad site.smooth site.flatten site.edit_points site.contours site.properties
@see coordinates views_3d levels

سطح التضاريس هو سطح الموقع المبني من نقاط ذات مناسيب. الأوامر في تبويب "عمارة"، مجموعة الموقع.

## steps
1. سطح تضاريس بالنقاط: [[cmd:site.toposolid]]: انقر نقاطًا في المخطط، ورقم + `Enter` يحدد منسوب النقاط التالية، و`Enter` ينشئه.
2. سطح تضاريس من ملف مسح: [[cmd:site.toposolid_import]]: نقاط CSV أو TXT أو XYZ أو PTS أو TSV، أو DXF وIFC.
3. حد سطح التضاريس: [[cmd:site.boundary]]؛ منطقة فرعية بمادتها الخاصة: [[cmd:site.subregion]].
4. منصة المبنى: [[cmd:site.pad]]: ارسم المحيط، ورقم + `Enter` يحدد المنسوب؛ وتظهر أحجام الحفر والردم في شريط الحالة.
5. تنعيم منطقة أو تسويتها: [[cmd:site.smooth]]، [[cmd:site.flatten]]؛ نقاط مفردة: [[cmd:site.edit_points]] (في 3D اسحب المقبض عموديًا).
6. تُظهر الخطوط الكنتورية وتُخفى بـ [[cmd:site.contours]]؛ خصائص الموقع: [[cmd:site.properties]].

## keys
- `Enter` - إنهاء المحيط أو التطبيق
- `Backspace` - حذف آخر نقطة
- `Esc` - خروج

## tips
- من المريح تجهيز التضاريس من خلفية DWG أو PDF ([[topic:import_cad]]).
- موضع المشروع بالنسبة إلى الإحداثيات المشتركة: [[topic:coordinates]].
- للمواقع الكبيرة ينبغي أن تكون النقاط كافية حتى لا يتهدل السطح بينها.
