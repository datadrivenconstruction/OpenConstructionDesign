# المواد وأنماط الكائنات
@tags مادة, أنماط الكائنات, لون, تهشير, material, object styles
@context mgr.materials mgr.object_styles
@commands mgr.materials mgr.object_styles view.filters
@see wall_layers visibility

تحدد المادة لون الطبقة ونمطها؛ ويحدد نمط الكائن خطوط الفئة وتعبئتها في العروض.

## steps
1. قائمة مواد المشروع: [[cmd:mgr.materials]]. تُسند المواد عبر طبقات النوع ([[topic:wall_layers]]).
2. أسند مادة إلى طبقة في نوع ([[topic:wall_layers]]).
3. سماكات الخطوط وألوانها لكل فئة: [[cmd:mgr.object_styles]].
4. مرشحات الظهور: [[cmd:view.filters]].
5. تحصل أوجه الأشكال على المواد بـ "طلاء" ([[cmd:mass.paint]]).
6. تحقق من النتيجة في المخطط والمقطع و3D: يعتمد التهشير على المقياس.

## keys
- `Ctrl+Z` - تراجع

## tips
- مادة واحدة وطبقات كثيرة: غيّرها في مكان واحد.
