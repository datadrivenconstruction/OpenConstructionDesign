# الفتحات والمجاري الرأسية
@tags فتحة, مجرى رأسي, ثقب, قص, فراغ, opening, shaft
@context arch.shaft arch.opening str.slab_opening
@commands arch.shaft arch.opening str.slab_opening arch.roof_opening arch.ceiling_opening arch.dormer
@see floors roofs ceilings doors_windows

تقطع الفتحة ثقبًا في عنصر مضيف واحد؛ والمجرى الرأسي فتحة رأسية تقطع كل أرضية وسقف وسقف معلق في مسارها.

## steps
1. فتحة جدار: `OP` ([[cmd:arch.opening]]). يقطع الباب أو النافذة فتحته الخاصة ([[topic:doors_windows]]).
2. فتحة أرضية: `SO` ([[cmd:str.slab_opening]]) - ارسم المحيط في المخطط.
3. مجرى رأسي: `SH` ([[cmd:arch.shaft]]) - انقر نقاط المحيط، ويُنهي `Enter`.
4. فتحات السقف والسقف المعلق: [[cmd:arch.roof_opening]] و[[cmd:arch.ceiling_opening]]؛ نافذة سقفية بارزة - [[cmd:arch.dormer]].
5. يُعدَّل محيط الفتحة بالمقابض.
6. تظهر النتيجة في المخطط والمقطع و3D.

## keys
- `SO` - فتحة بلاطة
- `SH` - مجرى رأسي
- `Enter` - إنهاء المحيط، `Esc` - خروج

## tips
- يقطع المجرى الرأسي كل أرضية وسقف وسقف معلق يعبره - دون حاجة إلى تعديل كل منها.
- لإزالة فتحة احذف عنصرها؛ ويُستعاد العنصر المضيف كاملًا.
