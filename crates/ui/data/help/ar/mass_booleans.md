# العمليات المنطقية على الأشكال
@tags اتحاد, طرح, تقاطع, عملية منطقية, ضم, قص, union, subtract, boolean
@context mass.union mass.subtract mass.intersect mass.join mass.unjoin mass.cut
@commands mass.union mass.subtract mass.intersect mass.join mass.unjoin mass.cut
@see masses mass_by_face

تجمع العمليات المنطقية المجسمات وتطرحها وتحسب تقاطعها. تبقى النتيجة قابلة للتحرير: لا تختفي الأشكال المصدر.

## steps
1. نفّذ الأمر وانقر الأشكال في 3D واحدًا تلو الآخر.
2. اتحاد - [[cmd:mass.union]]؛ طرح - [[cmd:mass.subtract]] (أولًا الشكل المطروح منه ثم الشكل المطروح)؛ تقاطع - [[cmd:mass.intersect]].
3. لوصل هندسي دائم بين عنصرين: [[cmd:mass.join]]؛ ولإلغائه - [[cmd:mass.unjoin]].
4. قص عنصر بآخر دون دمج - [[cmd:mass.cut]] (أولًا العنصر القاطع ثم المقطوع).
5. تحقق من النتيجة في 3D: تحصل الأوجه بعد العملية على تسميات.
6. يُتراجع عن كل عملية بـ `Ctrl+Z` واحدة.

## keys
- `Ctrl+Z` - تراجع
- `Esc` - مغادرة الأمر

## tips
- الأشكال الفراغية (`mass.void`) هي الطرح نفسه لكنه قابل للعكس ومعاملي: [[topic:masses]].
- تُفحص نتائج العمليات المنطقية: لا يُنشأ مجسم غير صالح ويُعرض السبب.
- تنتقل العناصر المبنية على الأوجه إلى الأوجه الجديدة بعد العملية.
