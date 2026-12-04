# الظهور ورسومات العرض
@tags ظهور, إخفاء, عزل, مرشحات, قالب العرض, رسومات, visibility, hide, isolate
@context mod.hide mod.isolate mod.reveal mod.apply_hide view.hide_cat view.filters view.template view.detail_level view.thin_lines
@commands mod.hide mod.isolate mod.reveal mod.apply_hide view.hide_cat view.filters view.template view.detail_level view.thin_lines
@see big_files section_box selection

الظهور خاص بكل عرض: يمكنك إخفاء العناصر أو عزلها مؤقتًا، وإخفاء فئة، وإعداد مرشحات، وتطبيق قالب عرض. لا يُمَس النموذج - يتغير ما تراه فقط.

## steps
1. حدّد عناصر واضغط `HH` ([[cmd:mod.hide]]) لإخفائها، أو `HI` ([[cmd:mod.isolate]]) لإبقائها وحدها.
2. إخفاء فئة كاملة: `HC` ([[cmd:view.hide_cat]]).
3. أعد كل شيء بـ [[cmd:mod.reveal]] (`HR`). أثناء الإخفاء أو العزل يحصل العرض على إطار وشارة؛ والعلامة × على الشارة تعيد الضبط أيضًا.
4. لجعل الإخفاء دائمًا في العرض طبّقه: [[cmd:mod.apply_hide]] (`HA`).
5. الرسومات المعتمدة على القواعد ([[cmd:view.filters]])، وقوالب العرض ([[cmd:view.template]])، ومستوى التفصيل ([[cmd:view.detail_level]])، والخطوط الرفيعة ([[cmd:view.thin_lines]]).

## keys
- `HH` - إخفاء، `HI` - عزل، `HR` - إظهار
- `HA` - تطبيق على العرض

## tips
- يعمل الإخفاء والعزل في المخطط والمقطع والواجهة و3D؛ ولا يظهر الباب أو النافذة إلا مع مضيفه.
- العزل الأداة الرئيسية للنماذج الكبيرة: [[topic:big_files]].
- تبقى العناصر المخفية في الجداول والتصدير - فهي لا تُحذف.
