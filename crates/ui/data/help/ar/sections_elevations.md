# المقاطع والواجهات
@tags مقطع, واجهة, قطع, واجهة رئيسية, section, elevation, facade
@context arch.section view.section view.elevation view.section_here view:section
@commands arch.section view.section view.elevation view.section_here
@see views_3d sheets levels

يعرض المقطع قطعًا دقيقًا للنموذج على امتداد خط في المخطط، مع الخطوط المرئية خلف المستوى. وتُبنى الواجهات لكل اتجاه من الاتجاهات الأصلية.

## steps
1. مقطع: `SN` ([[cmd:view.section]]) أو [[cmd:arch.section]] - ثلاث نقرات في المخطط: بداية الخط ونهايته، ثم العمق وجهة النظر.
2. يُفتح العرض في تبويب وفي متصفح المشروع.
3. الواجهات الأربع دفعة واحدة: `EV` ([[cmd:view.elevation]]).
4. يعمل الإخفاء والعزل في المقاطع كما في المخطط ([[topic:visibility]]).
5. ضع المقاطع على اللوحات ([[topic:sheets]]).

## keys
- `SN` - مقطع، `EV` - واجهات
- `Ctrl+1` - العودة إلى المخطط

## tips
- يُبنى المقطع من هندسة دقيقة: تبدو طبقات الجدران والفتحات والأرضيات كما نُفّذت.
- الأبعاد والمناسيب في المقطع هي نفسها `DI` و`SE` ([[topic:dimensions]]).
