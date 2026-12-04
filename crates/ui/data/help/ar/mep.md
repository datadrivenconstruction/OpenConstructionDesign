# MEP: المسارات
@tags مجرى, أنبوب, حامل كابلات, قناة, وصلة, MEP, duct, pipe
@context mep.duct mep.pipe mep.tray mep.conduit mep.fitting ctx.mep.fitting mep.connect sel:mep
@commands mep.duct mep.pipe mep.tray mep.conduit mep.fitting mep.connect ctx.mep.fitting
@see mep_equipment mep_systems clash

المسارات هي المجاري والأنابيب وحوامل الكابلات والقنوات. تُبنى في 3D من نقاط ذات مناسيب؛ وتُستكمل الوصلات والانعطافات بالتجهيزات.

## steps
1. مجرى `DT` ([[cmd:mep.duct]])، أنبوب `PI` ([[cmd:mep.pipe]])، حامل `CT` ([[cmd:mep.tray]]).
2. اختر الحجم والمنسوب والنظام في شريط الخيارات؛ وانقر نقاط المسار.
3. يُنهي `Enter` المسار كسجل واحد؛ وتضيف التجهيزات عند الانعطافات بواسطة النموذج.
4. القناة والتجهيزات اليدوية وربط مسار بمعدة: [[cmd:mep.conduit]]، [[cmd:mep.fitting]]، [[cmd:mep.connect]].
5. تُغيَّر الأحجام في الخصائص.
6. التجميع في نظام وفحص الاتصال: [[topic:mep_systems]].

## keys
- `DT` مجرى، `PI` أنبوب، `CT` حامل
- `Enter` - إنهاء، `Esc` - خروج

## tips
- على مقطع مسار محدد يضع [[cmd:ctx.mep.fitting]] ("إدراج وصلة") انتقالًا إلى حجم آخر على مسافة من بداية المقطع، أو سدادة على طرف مفتوح. تتحقق الشبكة من ملاءمة الوصلة؛ وهي خطوة تراجع واحدة.
- افحص التقاطعات مع الإنشائي: [[topic:clash]].
- تظهر المسارات في المخطط وفي 3D.
- المعدات والنهايات الطرفية: [[topic:mep_equipment]].
