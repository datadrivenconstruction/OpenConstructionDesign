# الأشكال (الكتل)
@tags كتلة, شكل, حجم, بثق, دفع وسحب, دوران, مسار, mass, extrude, push pull
@context mass.extrude mass.revolve mass.sweep mass.blend mass.swept_blend mass.void mass.push_pull mass.fillet mass.chamfer mass.shell mass.offset mass.split_face mass.push_region mass.draft mass.paint sel:mass
@commands mass.extrude mass.revolve mass.sweep mass.blend mass.swept_blend mass.void mass.push_pull mass.fillet mass.chamfer mass.shell mass.offset mass.split_face mass.push_region mass.draft mass.paint
@see mass_booleans mass_by_face views_3d

تبويب "أشكال" مخصص للتصميم الحجمي المفاهيمي. الشكل مجسم ذو أوجه ثابتة؛ وتبني لاحقًا على أوجهه الجدران والأرضيات والأسقف والجدران الستائرية.

## steps
1. نفّذ [[cmd:mass.extrude]] وانقر نقاط المحيط في المخطط؛ يغلق `Enter` المحيط، ثم اكتب الارتفاع. طرق أخرى: [[cmd:mass.revolve]] (المركز، نصف القطر، الارتفاع)، [[cmd:mass.sweep]] (المسار، حجم المقطع)، [[cmd:mass.blend]]، [[cmd:mass.swept_blend]].
2. الشكل الفراغي [[cmd:mass.void]] يقتطع الحجم من المجسمات المتقاطعة معه.
3. في 3D اختر وجهًا؛ يسحبه [[cmd:mass.push_pull]]: اسحب مع معاينة حية أو اكتب مسافة واضغط `Enter`.
4. اختر وجهين متجاورين واكتب نصف القطر لـ [[cmd:mass.fillet]] (تدوير) أو الضلع لـ [[cmd:mass.chamfer]] (شطف)؛ فرّغ بـ [[cmd:mass.shell]] (أوجه مفتوحة أو `Enter` لغلاف مغلق، واكتب السماكة)؛ وانقل الأوجه بـ [[cmd:mass.offset]].
5. قسّم وجهًا في المنتصف ([[cmd:mass.split_face]]) ولوّنه بالمادة التالية ([[cmd:mass.paint]]).
   ارسم محيطًا مباشرة على وجه مستوٍ بـ [[cmd:mass.push_region]] (الوجه هو مستوى العمل؛ انقر الزاوية الأولى أو انقر مرتين على الأخيرة، واكتب الارتفاع) وأمِل الأوجه بـ [[cmd:mass.draft]] (اكتب الزاوية؛ يحدد الوجه الأفقي المستوى المحايد).
   الشكل الحر: يمدّ [[cmd:mass.freeform]] سطحًا ناعمًا فوق زاويتين في المخطط (اكتب الارتفاع)؛ اخترْه في 3D واكتب حجم اللوح لـ [[cmd:mass.panelize]] أو سماكة السقف لـ [[cmd:mass.surface_shell]] أو سماكة الغلاف لـ [[cmd:mass.thicken]].
6. بعد ذلك: العمليات المنطقية ([[topic:mass_booleans]]) والعناصر من الوجه ([[topic:mass_by_face]]).

## keys
- `Push/Pull` في 3D: اسحب وجهًا أو اكتب مسافة
- `Enter` - تطبيق، `Esc` - إلغاء
- `Ctrl+Z` - تراجع، `Ctrl+3` - 3D

## tips
- تحمل الأوجه تسميات ثابتة: تتبع العناصر المبنية على وجه الشكل عند تغيّره.
- إذا اختفى وجه يبقى العنصر "يتيمًا" مع تحذير ولا يختفي.
- لتقدير الحجم والمساحة استخدم الجداول ([[topic:schedules]]).
