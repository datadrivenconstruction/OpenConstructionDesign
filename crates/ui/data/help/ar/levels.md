# المستويات
@tags مستوى, طابق, منسوب, ارتفاع, level, storey
@context mgr.level arch.level str.level mgr.level_rename mgr.level_delete view.level_up view.level_down view.underlay
@commands mgr.level arch.level mgr.level_rename mgr.level_delete view.level_up view.level_down view.underlay view.plan
@see grids walls navigation_2d

تحدد المستويات الارتفاعات: ترتبط بها الجدران والأرضيات ومخططات الطوابق. يتبع عرض المخطط مستوى دائمًا، وتُرسم العناصر الجديدة عليه.

## steps
1. بدّل المستويات وشاهد مناسيبها في متصفح المشروع أو في مقطع / واجهة ([[topic:sections_elevations]]).
2. نفّذ [[cmd:mgr.level]] (`LV`): يطلب مربع حوار "مستوى جديد" اسمًا ومنسوبًا بالأمتار (مثل `3,000`)؛ يُنشأ المستوى ويصبح نشطًا.
3. يتبع عرض المخطط المستوى النشط دائمًا؛ ويعيد [[cmd:view.plan]] إلى المخطط.
4. يفتح [[cmd:mgr.level_rename]] (`LR`) مربع حوار "مستوى" للمستوى الحالي (الاسم والمنسوب)؛ ويحذف [[cmd:mgr.level_delete]] (`LX`) المستوى الحالي.
5. بدّل الطوابق بـ `Ctrl+PageUp` / `Ctrl+PageDown`.
6. لمحاذاة الجدران فعّل خلفية المستوى الأدنى - `UL` ([[cmd:view.underlay]]).

## keys
- `LV` - مستوى جديد
- `LR` - إعادة تسمية / تغيير المنسوب، `LX` - حذف
- `Ctrl+PageUp` / `Ctrl+PageDown` - مستوى أعلى / أدنى
- `UL` - خلفية المستوى الأدنى

## tips
- تتبع الجدران المرتبطة بمستوى منسوبه؛ ويمكن ربط قمة الجدار بالمستوى الأعلى ([[topic:wall_profile]]).
- علامات المستويات وامتداداتها لكل عرض على حدة ويمكن سحبها بالمقابض على مقطع.
