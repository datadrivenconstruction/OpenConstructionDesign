# عناصر من وجه الشكل
@tags حسب الوجه, أرضيات الكتلة, جدار من وجه, بلاطة من وجه, by face
@context mass.wall_by_face mass.curtain_by_face mass.slab_by_face mass.roof_by_face mass.floors
@commands mass.wall_by_face mass.curtain_by_face mass.slab_by_face mass.roof_by_face mass.floors
@see masses walls floors roofs curtain_walls

من الشكل تحصل على عناصر مبنى حقيقية: جدران وجدران ستائرية على الأوجه الرأسية، وأرضيات على الأفقية، وأسقف على العلوية. يتم الربط بتسمية الوجه، لذا تتبع العناصر الشكل.

## steps
1. نفّذ أمرًا وانقر وجهًا من شكل في 3D.
2. [[cmd:mass.floors]] - "أرضيات الكتلة": مقاطع الشكل عند المستويات، وتُحسب مساحات الأرضيات فورًا.
3. [[cmd:mass.wall_by_face]] - انقر وجهًا رأسيًا؛ ويُنشئ [[cmd:mass.curtain_by_face]] جدارًا ستائريًا.
4. [[cmd:mass.slab_by_face]] - انقر وجهًا أفقيًا (أرضية)؛ [[cmd:mass.roof_by_face]] - انقر وجهًا علويًا أو مائلًا (سقف).
5. غيّر الشكل (`Push/Pull`، إزاحة): تُعاد بناء الجدران والأرضيات.
6. إذا اختفى وجه يبقى العنصر مع تحذير - أعد ربطه.

## keys
- `Enter` - تطبيق
- `Esc` - خروج
- `Ctrl+Z` - تراجع، بما في ذلك سلسلة الربط

## tips
- عند حذف شكل تُعالَج العناصر المرتبطة بسلسلة؛ ويعيد التراجع كل شيء.
- طبقات الجدران والأرضيات تأتي من النوع المختار: [[topic:wall_layers]].
- مفيد للخيارات السريعة: غيّر الكتلة دون إعادة رسم المبنى.
