# التعديل: نقل ونسخ وتدوير وغيرها
@tags تعديل, نقل, نسخ, تدوير, مرآة, مصفوفة, محاذاة, إزاحة, قص, modify, move, copy
@context mod.move mod.copy mod.rotate mod.scale mod.mirror mod.mirror_draw mod.array mod.offset mod.trim mod.split mod.align mod.extend mod.match mod.delete mod.cut_geom
@commands mod.move mod.copy mod.rotate mod.scale mod.mirror mod.mirror_draw mod.array mod.offset mod.trim mod.split mod.align mod.extend mod.match mod.delete
@see selection snaps undo_history clipboard

تعمل أوامر التعديل على التحديد الحالي: حدّد العناصر أولًا ثم نفّذ الأمر. تُعاد حسابات الوصلات والفتحات والأبعاد تلقائيًا، وتكون النتيجة بندًا واحدًا في السجل.

## steps
1. نفّذ أمرًا؛ يطلب التحديد بنفسه ("حدّد العناصر، `Enter` - تم")، أو يستخدم العناصر المحددة مسبقًا ([[topic:selection]]).
2. الأوامر: [[cmd:mod.move]] (`MV`)، [[cmd:mod.copy]] (`CO`)، [[cmd:mod.rotate]] (`RO`)، [[cmd:mod.mirror]] (`MM`)، [[cmd:mod.array]] (`AR`).
3. اختر نقطة الأساس والنقطة الثانية - أو اكتب رقمًا: المسافة (نقل)، الزاوية (تدوير)، العدد (مصفوفة). في شريط الخيارات "نسخ" و"تقييد" و"متعدد" و"العدد" و"إلى الأخير" و"قطري".
4. الجدران: [[cmd:mod.align]] (`AL`، اختر خط المرجع ثم الجدار)، [[cmd:mod.offset]] (`OF`، انقر الجهة واكتب مسافة)، [[cmd:mod.trim]] (`TR`، قص حتى الزاوية)، [[cmd:mod.extend]] (`EX`، اختر الحد ثم الجدران)، [[cmd:mod.split]] (`SL`، انقر نقطة أو اكتب المسافة من الطرف).
5. أكّد بـ `Enter` أو بنقرة. مرآة حول محور مرسوم - [[cmd:mod.mirror_draw]] (`DM`)؛ ويبقى الأصل مع خيار "نسخ".
6. حذف التحديد - [[cmd:mod.delete]] (`DE`، `Del`).

## keys
- `MV` `CO` `RO` `MM` `DM` - نقل، نسخ، تدوير، مرآة (اختيار محور / رسم محور)
- `AR` - مصفوفة، `OF` - إزاحة، `AL` - محاذاة
- `TR` / `EX` / `SL` - قص، تمديد، تقسيم
- `Space` - في التدوير: اختيار مركز جديد
- `Del` - حذف

## tips
- يمكن أيضًا نقل العناصر المحددة بمقابضها دون أمر.
- يعمل الالتقاط (`Tab`) في كل أوامر التعديل: [[topic:snaps]].
