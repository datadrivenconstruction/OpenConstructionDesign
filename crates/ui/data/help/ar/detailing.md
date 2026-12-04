# التفصيل ثنائي الأبعاد
@tags تفصيل, تهشير, منطقة معبأة, سحابة مراجعة, مفتاح رموز, خط تفصيل, detail, hatch
@context ann.detail ann.region ann.detail_line ann.cloud ann.legend
@commands ann.detail ann.region ann.detail_line ann.cloud ann.legend
@see tags_text dimensions sheets

عناصر 2D موجودة في عرض واحد فقط وليست جزءًا من النموذج: التفاصيل والخطوط والمناطق المعبأة وسحب المراجعة ومفاتيح الرموز.

## steps
1. خط تفصيل: `DL` ([[cmd:ann.detail_line]]) - مقاطع فوق العرض.
2. تهشير وتعبئة: `FG` ([[cmd:ann.region]]) - ارسم محيطًا مغلقًا واختر نمطًا.
3. تفصيل من المكتبة: `DC` ([[cmd:ann.detail]]) - أدرج تفصيلًا جاهزًا.
4. سحابة مراجعة: `RC` ([[cmd:ann.cloud]]) - أحِط المنطقة المتغيرة.
5. مفتاح الرموز: `LG` ([[cmd:ann.legend]]) - جدول رموز للوحة.
6. ضع العرض على لوحة ([[topic:sheets]]) - تذهب عناصر 2D إلى الطباعة.

## keys
- `DL` `FG` `DC` `RC` `LG`
- `Enter` - إنهاء المحيط
- `C` - إغلاق الخط
- `Backspace` - حذف آخر نقطة
- `Esc` - خروج

## tips
- عناصر 2D تخص العرض لا النموذج: فهي غائبة عن المخططات الأخرى.
- ضع السحب قبل إصدار اللوحات المعدّلة مباشرة.
- تُحذف الخطوط والمناطق بالتحديد العادي و`Del`.
