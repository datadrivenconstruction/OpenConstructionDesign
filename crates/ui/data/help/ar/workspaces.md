# الواجهات وتخطيطات اللوحات
@tags واجهة, تخطيط, مساحة عمل, لوحات, interface, layout, workspace
@context ui.layout.settings ui.layout.next ui.layout.prev ui.layout.set.1 ui.layout.set.2 ui.layout.set.3 ui.layout.set.4 ui.layout.set.5 view.ui ui.layout.back
@commands ui.layout.settings ui.layout.next ui.layout.prev ui.layout.set.1 ui.layout.set.2 ui.layout.set.3 ui.layout.set.4 ui.layout.set.5
@see interface shortcuts

توجد خمس واجهات جاهزة: "الشريط الكلاسيكي" و"السياقية" و"مخطط + 3D" و"التركيز" و"نموذج + جدول". بدّل بينها بتركيبة مفاتيح واحدة بحسب المهمة.

تُطوى اللوحات إلى أشرطة بـ `Ctrl+B` (متصفح المشروع) و`Ctrl+Alt+B` (الخصائص) و`Ctrl+Alt+I` (الفحوص)؛ ويُخفي `Ctrl+Shift+F1` كل شيء عدا عرض النموذج. في نافذة ضيقة (أقل من 1280 بكسل) تُطوى الخصائص إلى شريط من تلقاء نفسها وتعود عند توفر المساحة.

## steps
1. اضغط `Ctrl+Alt+1`...`Ctrl+Alt+5` لاختيار واجهة ([[cmd:ui.layout.set.1]] - [[cmd:ui.layout.set.5]]).
2. التبديل الدوري: `Ctrl+Alt+L` ([[cmd:ui.layout.next]]) للأمام، `Ctrl+Alt+Shift+L` ([[cmd:ui.layout.prev]]) للخلف.
3. تناسب "مخطط + 3D" الرسم مع التحكم بالحجم؛ وتناسب "نموذج + جدول" البيانات؛ وتجرّد "التركيز" كل ما هو زائد.
4. إعدادات الواجهة - [[cmd:ui.layout.settings]]: الكثافة واللوحات والشريط.
5. يمكن فتح عدة عروض في تبويبات؛ ويُشارَك التحديد بينها.

## keys
- `Ctrl+Alt+1`...`5` - الواجهات
- `Ctrl+Alt+L` / `Ctrl+Alt+Shift+L` - التالية / السابقة

## tips
- يتزامن التحديد بين العروض المتجاورة: أبقِ مخططًا و3D وجدولًا جنبًا إلى جنب.
- تُحفظ الواجهة المختارة بين مرات التشغيل.
