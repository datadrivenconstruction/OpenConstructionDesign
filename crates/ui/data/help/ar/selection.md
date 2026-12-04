# تحديد العناصر
@tags تحديد, اختيار, تحديد بإطار, مرشح, select, selection, filter
@context edit.select_all mod.select_same_cat mod.select_same_cat_project mod.select_similar_project
@commands edit.select_all mod.select_same_cat mod.select_same_cat_project mod.select_similar_project mod.select_similar mod.select_filter
@see query_bulk modify visibility

التحديد هو الحالة الساكنة للمحرر: يبدأ كل إجراء بعناصر محددة. يُظهر العنصر المحدد فورًا مقابض وأبعادًا مؤقتة؛ ولا يوجد وضع تحرير منفصل.

## steps
1. انقر عنصرًا. النقر على مساحة فارغة يمسح التحديد.
2. `Ctrl`+نقرة تضيف عنصرًا إلى التحديد؛ و`Shift`+نقرة تستبعده. يحدد السحب بإطار: من اليسار إلى اليمين يأخذ ما هو بداخله بالكامل (نافذة)، ومن اليمين إلى اليسار يأخذ كل ما يلمسه (تقاطع).
3. يبدّل `Tab` فوق المؤشر بين المرشحين تحته.
4. حدّد كل شيء في العرض بـ `Ctrl+A` ([[cmd:edit.select_all]]).
5. وسّع التحديد: [[cmd:mod.select_same_cat]] (الفئة نفسها في العرض) أو [[cmd:mod.select_same_cat_project]] (المشروع كله).
6. ضيّقه بمرشح ([[cmd:mod.select_filter]]، `SX`) - حسب الفئة أو المثبت أو الارتباطات.
7. يظهر تفصيل التحديد في شريط الحالة.

## keys
- `Ctrl` + نقرة - إضافة
- `Ctrl` + إطار - إضافة، `Shift` + نقرة - استبعاد
- `Tab` - المرشح التالي
- `Ctrl+A` - تحديد الكل في العرض
- `Ctrl+Shift+A` - تحديد المماثل
- `Esc` - مسح التحديد

## tips
- سحب عنصر محدد يحركه بمقابضه؛ وينفَّذ النسخ بأمر النسخ.
- لشروط مثل "أبواب أعرض من 900" استخدم استعلامًا ([[topic:query_bulk]]).
