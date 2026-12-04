# المعدات والتجهيزات
@tags معدات, تجهيزات, إنارة, مقبس, مخرج هواء, equipment, fixture
@context mep.equipment mep.terminal mep.fixture mep.device mep.light
@commands mep.equipment mep.terminal mep.fixture mep.device mep.light mep.connect
@see mep mep_systems components

توضع الأجهزة كالمكوّنات لكن لها وصلات توصيل ترتبط بها المسارات.

## steps
1. معدة - `ME` ([[cmd:mep.equipment]]): توضع كمكوّن ([[topic:components]]).
2. مخارج الهواء والتجهيزات الصحية والأجهزة الكهربائية والإنارة: [[cmd:mep.terminal]]، [[cmd:mep.fixture]]، [[cmd:mep.device]]، [[cmd:mep.light]].
3. اختر نوعًا في شريط الخيارات وانقر الموضع؛ يدوّر `Space` 90 درجة.
4. ربط مسار بوصلة جهاز: `CN` ([[cmd:mep.connect]]).
5. جمّع كل شيء في نظام: [[topic:mep_systems]].

## keys
- `ME` - معدة
- `Space` - تدوير 90 درجة

## tips
- تُحمَّل العائلات الجديدة عبر المكتبة ([[topic:families]]).
