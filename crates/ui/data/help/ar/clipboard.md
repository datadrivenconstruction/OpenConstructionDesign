# الحافظة
@tags حافظة, نسخ, لصق, قص, clipboard
@context edit.cut edit.copy edit.paste edit.paste_aligned mod.cut mod.copy_clip mod.paste
@commands edit.cut edit.copy edit.paste edit.paste_aligned mod.cut mod.copy_clip mod.paste
@see modify selection

يمكن نسخ العناصر إلى الحافظة ولصقها في عروض ومستويات ومشاريع أخرى. يحافظ اللصق على المواضع النسبية.

## steps
1. حدّد العناصر.
2. نسخ - `Ctrl+C` ([[cmd:edit.copy]])؛ قص - `Ctrl+X` ([[cmd:edit.cut]]).
3. لصق - `Ctrl+V` ([[cmd:edit.paste]]): تتبع المعاينة المؤشر، انقر على الموضع.
4. لصق محاذٍ - `Ctrl+Shift+V` ([[cmd:edit.paste_aligned]]): مناسب للنسخ إلى مستوى آخر.
5. أوامر الشريط [[cmd:mod.copy_clip]] و[[cmd:mod.cut]] و[[cmd:mod.paste]] تؤدي الوظيفة نفسها.
6. بعد اللصق تحقق من الوصلات وارتباطات المستويات.

## keys
- `Ctrl+C` `Ctrl+X` `Ctrl+V`
- `Ctrl+Shift+V` - لصق محاذٍ
- `Ctrl+Z` - تراجع

## tips
- للنسخ داخل العرض الواحد يكون `CO` أو السحب مع `Ctrl` أبسط ([[topic:modify]]).
- اللصق في مستوى آخر يحافظ على التخطيط، وتأتي الارتفاعات من المستوى.
- اللصق بند واحد في السجل.
