# الملفات والمشاريع
@tags ملف, مشروع, جديد, فتح, تنظيف, file, project, purge
@context file.new file.open file.save file.save_as mgr.project_info mgr.purge
@commands file.new file.open file.save file.save_as mgr.project_info mgr.purge
@see autosave import_ifc export

المشروع ملف قاعدة بيانات واحد. هنا عمليات الملفات الرئيسية وأوامر تنظيم المشروع.

## steps
1. تعرض شاشة البدء "نموذج جديد" (ابدأ بجدار) و"فتح..." و"استيراد" وقائمة الملفات الأخيرة. يفتح `Ctrl+O` ([[cmd:file.open]]) والقائمة "ملف > استيراد..." نافذة "استيراد": `.ifc` / `.ifczip` و`.dxf` / `.dwg` و`.pdf` و`.xlsx` و`.rvt` / `.rfa`.
2. احفظ بـ `Ctrl+S` ([[cmd:file.save]])؛ ويحفظ `Ctrl+Shift+S` ([[cmd:file.save_as]]) باسم آخر. تحمي لقطات الحفظ التلقائي العمل بين عمليات الحفظ: [[topic:autosave]].
3. معلومات المشروع (الاسم، العنوان، العميل، الجهة، التوقيعات، المرحلة) - [[cmd:mgr.project_info]].
4. التنظيف: يزيل [[cmd:mgr.purge]] (`PU`) الأنواع والعائلات غير المستخدمة؛ وتراجع واحد يعيدها.
5. للتبادل مع برامج أخرى - [[topic:export]]؛ وللملفات الخارجية - [[topic:import_ifc]]، [[topic:import_rvt]].

## keys
- `Ctrl+O` - فتح / استيراد
- `Ctrl+Z` - تراجع

## tips
- المشروع ملف قاعدة بيانات واحد؛ احتفظ بالنسخ منفصلة.
- المنزل النموذجي: [[cmd:help.sample]].
