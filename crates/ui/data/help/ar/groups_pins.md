# المجموعات والتثبيت
@tags مجموعة, تثبيت, قفل, group, pin, lock
@context mod.group mod.ungroup mod.pin mod.unpin
@commands mod.group mod.ungroup mod.pin mod.unpin
@see modify selection

تجمع المجموعة العناصر لتتحرك وتُنسخ معًا. ويحمي التثبيت العنصر من النقل غير المقصود.

## steps
1. حدّد العناصر واضغط `Ctrl+G` ([[cmd:mod.group]]) لإنشاء مجموعة.
2. تتحرك المجموعة وتُنسخ كوحدة (`MV`، `CO`).
3. فك المجموعة - `Ctrl+Shift+G` ([[cmd:mod.ungroup]]).
4. تثبيت - `PN` ([[cmd:mod.pin]]): لا يمكن نقل العنصر أو حذفه عن غير قصد.
5. إلغاء التثبيت - `UP` ([[cmd:mod.unpin]]).
6. تظهر العناصر المثبتة في مرشح التحديد: `SX` ([[topic:selection]]).

## keys
- `Ctrl+G` - مجموعة، `Ctrl+Shift+G` - فك المجموعة
- `PN` - تثبيت، `UP` - إلغاء التثبيت
- `Ctrl+Z` - تراجع

## tips
- ثبّت الشبكات والمستويات والخلفيات فور إعدادها.
- تناسب المجموعة التفاصيل النمطية المتكررة في الطوابق.
- لا يمنعك التثبيت من تغيير معاملات العنصر.
