# التنقل في المخطط
@tags مخطط, تحريك, تكبير, تنقل, ملاءمة, plan, pan, zoom
@context view.plan view.zoom_fit view.zoom_sel view.plan_here view:plan
@commands view.plan view.zoom_fit view.zoom_sel view.plan_here view.level_up view.level_down
@see navigation_3d levels snaps

المخطط هو عرض الرسم الرئيسي. يعرض المستوى النشط؛ ولا يغيّر التحريك والتكبير النموذج ولا يدخلان السجل.

## steps
1. التكبير: مرّر العجلة - يكبّر العرض حول المؤشر لا حول المركز. `Ctrl` + السحب بالزر الأوسط يكبّر بسلاسة؛ والنقر المزدوج به يعرض الكل.
2. التحريك: اضغط زر الفأرة الأوسط واسحب.
3. ملاءمة النموذج كله بـ [[cmd:view.zoom_fit]] (`Ctrl+0` أو `ZF`).
4. مخطط جديد لمستوى: [[cmd:view.plan]] (`PL`)؛ والعودة إلى المخطط من 3D أو من مقطع بـ `Ctrl+1` ([[cmd:view.plan_here]]).
5. غيّر المستوى بـ `Ctrl+PageUp` / `Ctrl+PageDown` ([[topic:levels]]).

## keys
- العجلة - تكبير نحو المؤشر، الزر الأوسط - تحريك
- `Ctrl` + الزر الأوسط - تكبير
- `Ctrl+0` - ملاءمة العرض
- `Ctrl+1` - المخطط هنا
- `Ctrl+PageUp` / `Ctrl+PageDown` - مستوى أعلى / أدنى

## tips
- تتكيف خطوة شبكة الالتقاط مع التكبير: كبّر لترسم بدقة أكبر.
- يمكنك التكبير والتحريك أثناء تنفيذ أمر - فلا يتوقف.
- أظهر المستوى الأدنى كخلفية ([[cmd:view.underlay]]، `UL`) لمحاذاة الجدران.
