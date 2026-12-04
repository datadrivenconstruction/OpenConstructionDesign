# الأسقف
@tags سقف, ميل, جملون, نافذة سقفية, بثق, roof, pitch, gable
@context arch.roof arch.roof_extrusion arch.dormer arch.roof_opening
@commands arch.roof arch.roof_extrusion arch.dormer arch.roof_opening mass.roof_by_face
@see wall_profile openings_shafts ceilings

يُبنى السقف من بصمة (منحدرات بميل محدد وجمالونات) أو ببثق مقطع على طول محور. تقطع النوافذ السقفية البارزة وفتحات السقف السقف بحسب رسم تخطيطي.

## steps
1. سقف من البصمة: `RF` ([[cmd:arch.roof]]) - انقر نقاط المحيط في المخطط؛ يُنهي `Enter` أو النقر على النقطة الأولى.
2. لكل حافة علامة "تحدد الميل": يبدّلها `Space` للحافة الأخيرة (حافة الجملون بلا ميل). زاوية الميل في شريط الخيارات.
3. سقف بالبثق: حدّد جدارًا مستقيمًا واحدًا ونفّذ `RX` ([[cmd:arch.roof_extrusion]]) - يُبنى مقطع جملون بزاوية 30 درجة فوق الجدار، بعمق أبعد جدار موازٍ.
4. نافذة سقفية بارزة: [[cmd:arch.dormer]] - محيط الفتحة على المنحدر.
5. فتحة السقف: [[cmd:arch.roof_opening]] - المحيط بالنقاط.
6. اربط قمم الجدران بالسقف بـ "ربط القمة" ([[topic:wall_profile]]).
7. شكل السقف المحدد: [[cmd:arch.roof_gable]]، [[cmd:arch.roof_hip]]، [[cmd:arch.roof_mansard]]؛ الوصل: [[cmd:arch.roof_join]]؛ الحواف: لوح الحافة [[cmd:arch.fascia]]، المزراب [[cmd:arch.gutter]]، النافذة السقفية المسطحة [[cmd:arch.skylight]].

## keys
- `RF` - سقف من البصمة، `RX` - بالبثق
- `Enter` - إنهاء المحيط
- `Space` - تبديل "تحدد الميل" على الحافة الأخيرة
- `Esc` - خروج

## tips
- سقف على وجه كتلة: [[cmd:mass.roof_by_face]] ([[topic:mass_by_face]]).
- تُضبط زاوية الميل في شريط الخيارات قبل إنهاء السقف.
