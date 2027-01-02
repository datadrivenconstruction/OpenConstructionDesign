; Unsigned per-user installer. Build: ISCC /DAppVersion=1.7.1 /DSourceDir=<dir with ddc-app.exe, ddc.exe, docs> /DOutDir=<out> ddc.iss
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "."
#endif
#ifndef OutDir
  #define OutDir "."
#endif

[Setup]
AppId={{6F1D2B7A-3C4E-4B8A-9D52-0DC0F5E1A7C3}
AppName=OpenConstructionDesign
AppVersion={#AppVersion}
AppPublisher=DataDrivenConstruction UG (haftungsbeschränkt)
AppContact=info@datadrivenconstruction.io
AppPublisherURL=https://github.com/datadrivenconstruction/OpenConstructionDesign
DefaultDirName={autopf}\OpenConstructionDesign
DefaultGroupName=OpenConstructionDesign
DisableProgramGroupPage=yes
; per-user by default (no admin); the dialog lets the user choose all-users
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
OutputDir={#OutDir}
OutputBaseFilename=OpenConstructionDesign-{#AppVersion}-windows-x64-setup
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2
SolidCompression=yes
UninstallDisplayName=OpenConstructionDesign
UninstallDisplayIcon={app}\ddc-app.exe
ChangesAssociations=yes
; tells running programs that PATH has changed
ChangesEnvironment=yes
WizardStyle=modern
SetupIconFile={#SourcePath}\..\..\crates\app\data\brand\design-appicon.ico
VersionInfoCompany=DataDrivenConstruction UG (haftungsbeschränkt)
VersionInfoCopyright=Copyright © 2026 Artem Boiko
VersionInfoProductName=OpenConstructionDesign
VersionInfoProductTextVersion={#AppVersion}
; the Windows language when the installer has it, else a choice with English preselected
ShowLanguageDialog=auto
; never close the program for the user: [Code] asks them to, so nothing unsaved is lost
CloseApplications=no

; only the translations the installed Inno Setup ships; a missing one is left out
[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
#if FileExists(CompilerPath + "Languages\Arabic.isl")
Name: "ar"; MessagesFile: "compiler:Languages\Arabic.isl"
#endif
#if FileExists(CompilerPath + "Languages\Bulgarian.isl")
Name: "bg"; MessagesFile: "compiler:Languages\Bulgarian.isl"
#endif
#if FileExists(CompilerPath + "Languages\Czech.isl")
Name: "cs"; MessagesFile: "compiler:Languages\Czech.isl"
#endif
#if FileExists(CompilerPath + "Languages\Danish.isl")
Name: "da"; MessagesFile: "compiler:Languages\Danish.isl"
#endif
#if FileExists(CompilerPath + "Languages\German.isl")
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
#endif
#if FileExists(CompilerPath + "Languages\Spanish.isl")
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
#endif
#if FileExists(CompilerPath + "Languages\Finnish.isl")
Name: "fi"; MessagesFile: "compiler:Languages\Finnish.isl"
#endif
#if FileExists(CompilerPath + "Languages\French.isl")
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
#endif
#if FileExists(CompilerPath + "Languages\Hebrew.isl")
Name: "he"; MessagesFile: "compiler:Languages\Hebrew.isl"
#endif
#if FileExists(CompilerPath + "Languages\Hungarian.isl")
Name: "hu"; MessagesFile: "compiler:Languages\Hungarian.isl"
#endif
#if FileExists(CompilerPath + "Languages\Italian.isl")
Name: "it"; MessagesFile: "compiler:Languages\Italian.isl"
#endif
#if FileExists(CompilerPath + "Languages\Japanese.isl")
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"
#endif
#if FileExists(CompilerPath + "Languages\Korean.isl")
Name: "ko"; MessagesFile: "compiler:Languages\Korean.isl"
#endif
#if FileExists(CompilerPath + "Languages\Dutch.isl")
Name: "nl"; MessagesFile: "compiler:Languages\Dutch.isl"
#endif
#if FileExists(CompilerPath + "Languages\Norwegian.isl")
Name: "no"; MessagesFile: "compiler:Languages\Norwegian.isl"
#endif
#if FileExists(CompilerPath + "Languages\Polish.isl")
Name: "pl"; MessagesFile: "compiler:Languages\Polish.isl"
#endif
#if FileExists(CompilerPath + "Languages\Portuguese.isl")
Name: "pt"; MessagesFile: "compiler:Languages\Portuguese.isl"
#endif
#if FileExists(CompilerPath + "Languages\BrazilianPortuguese.isl")
Name: "ptbr"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
#endif
#if FileExists(CompilerPath + "Languages\Russian.isl")
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"
#endif
#if FileExists(CompilerPath + "Languages\Swedish.isl")
Name: "sv"; MessagesFile: "compiler:Languages\Swedish.isl"
#endif
#if FileExists(CompilerPath + "Languages\Thai.isl")
Name: "th"; MessagesFile: "compiler:Languages\Thai.isl"
#endif
#if FileExists(CompilerPath + "Languages\Turkish.isl")
Name: "tr"; MessagesFile: "compiler:Languages\Turkish.isl"
#endif
#if FileExists(CompilerPath + "Languages\Ukrainian.isl")
Name: "uk"; MessagesFile: "compiler:Languages\Ukrainian.isl"
#endif
#if FileExists(CompilerPath + "Languages\Uzbek.isl")
Name: "uz"; MessagesFile: "compiler:Languages\Uzbek.isl"
#endif
#if FileExists(CompilerPath + "Languages\ChineseSimplified.isl")
Name: "zh"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
#endif

[CustomMessages]
; no prefix: the English text for any language without its own
AddToPath=Add the ddc command to PATH, so that AI assistants and terminals find it
PathRestart=Restart an AI assistant or terminal that is already open, so that it finds ddc.
PathOther=Another ddc comes first on PATH: %1
PathAllUsers=PATH is not changed for all users. The command is at: %1
PathFailed=PATH could not be changed. The command is at: %1
#if FileExists(CompilerPath + "Languages\Arabic.isl")
ar.AddToPath=إضافة الأمر ddc إلى PATH حتى تجده مساعدات الذكاء الاصطناعي ونوافذ الأوامر
ar.PathRestart=أعد تشغيل أي مساعد ذكاء اصطناعي أو نافذة أوامر مفتوحة حتى يجد ddc.
ar.PathOther=يوجد ddc آخر قبله في PATH: %1
ar.PathAllUsers=لا يتغير PATH عند التثبيت لجميع المستخدمين. مسار الأمر: %1
ar.PathFailed=تعذّر تغيير PATH. مسار الأمر: %1
#endif
#if FileExists(CompilerPath + "Languages\Bulgarian.isl")
bg.AddToPath=Добавяне на командата ddc в PATH, за да я намират ИИ асистентите и терминалите
bg.PathRestart=Рестартирайте отворените ИИ асистенти и терминали, за да намерят ddc.
bg.PathOther=Друг ddc е по-напред в PATH: %1
bg.PathAllUsers=При инсталиране за всички PATH не се променя. Командата е тук: %1
bg.PathFailed=PATH не можа да бъде променен. Командата е тук: %1
#endif
#if FileExists(CompilerPath + "Languages\Czech.isl")
cs.AddToPath=Přidat příkaz ddc do PATH, aby ho našli AI asistenti a terminály
cs.PathRestart=Restartujte otevřeného AI asistenta nebo terminál, aby našel ddc.
cs.PathOther=V PATH je dříve jiný ddc: %1
cs.PathAllUsers=Pro všechny uživatele se PATH nemění. Příkaz je zde: %1
cs.PathFailed=PATH se nepodařilo změnit. Příkaz je zde: %1
#endif
#if FileExists(CompilerPath + "Languages\Danish.isl")
da.AddToPath=Føj kommandoen ddc til PATH, så AI-assistenter og terminaler finder den
da.PathRestart=Genstart en åben AI-assistent eller terminal, så den finder ddc.
da.PathOther=En anden ddc kommer først i PATH: %1
da.PathAllUsers=PATH ændres ikke ved installation for alle brugere. Kommandoen ligger her: %1
da.PathFailed=PATH kunne ikke ændres. Kommandoen ligger her: %1
#endif
#if FileExists(CompilerPath + "Languages\German.isl")
de.AddToPath=Den Befehl ddc zum PATH hinzufügen, damit KI-Assistenten und Terminals ihn finden
de.PathRestart=Geöffnete KI-Assistenten oder Terminals neu starten, damit sie ddc finden.
de.PathOther=Ein anderes ddc steht im PATH davor: %1
de.PathAllUsers=Für alle Benutzer wird PATH nicht geändert. Der Befehl liegt hier: %1
de.PathFailed=PATH konnte nicht geändert werden. Der Befehl liegt hier: %1
#endif
#if FileExists(CompilerPath + "Languages\Spanish.isl")
es.AddToPath=Añadir el comando ddc al PATH para que los asistentes de IA y las terminales lo encuentren
es.PathRestart=Reinicie el asistente de IA o la terminal que esté abierta para que encuentre ddc.
es.PathOther=Otro ddc aparece antes en el PATH: %1
es.PathAllUsers=Para todos los usuarios no se cambia el PATH. El comando está en: %1
es.PathFailed=No se pudo cambiar el PATH. El comando está en: %1
#endif
#if FileExists(CompilerPath + "Languages\Finnish.isl")
fi.AddToPath=Lisää ddc-komento PATH-muuttujaan, jotta tekoälyavustajat ja päätteet löytävät sen
fi.PathRestart=Käynnistä avoinna oleva tekoälyavustaja tai pääte uudelleen, jotta se löytää ddc:n.
fi.PathOther=Toinen ddc on PATH-muuttujassa ensin: %1
fi.PathAllUsers=Kaikille käyttäjille asennettaessa PATH ei muutu. Komento on täällä: %1
fi.PathFailed=PATH-muuttujaa ei voitu muuttaa. Komento on täällä: %1
#endif
#if FileExists(CompilerPath + "Languages\French.isl")
fr.AddToPath=Ajouter la commande ddc au PATH pour que les assistants IA et les terminaux la trouvent
fr.PathRestart=Redémarrez l'assistant IA ou le terminal déjà ouvert pour qu'il trouve ddc.
fr.PathOther=Un autre ddc est placé avant dans le PATH : %1
fr.PathAllUsers=Pour tous les utilisateurs, le PATH n'est pas modifié. La commande se trouve ici : %1
fr.PathFailed=Le PATH n'a pas pu être modifié. La commande se trouve ici : %1
#endif
#if FileExists(CompilerPath + "Languages\Hebrew.isl")
he.AddToPath=הוספת הפקודה ddc אל PATH כדי שעוזרי בינה מלאכותית ומסופים ימצאו אותה
he.PathRestart=יש להפעיל מחדש עוזר בינה מלאכותית או מסוף פתוחים כדי שימצאו את ddc.
he.PathOther=ddc אחר מופיע קודם ב-PATH: %1
he.PathAllUsers=בהתקנה לכל המשתמשים PATH אינו משתנה. הפקודה נמצאת כאן: %1
he.PathFailed=לא ניתן היה לשנות את PATH. הפקודה נמצאת כאן: %1
#endif
#if FileExists(CompilerPath + "Languages\Hungarian.isl")
hu.AddToPath=A ddc parancs hozzáadása a PATH-hoz, hogy az MI-segédek és a terminálok megtalálják
hu.PathRestart=Indítsa újra a már megnyitott MI-segédet vagy terminált, hogy megtalálja a ddc-t.
hu.PathOther=Egy másik ddc előrébb van a PATH-ban: %1
hu.PathAllUsers=Minden felhasználós telepítésnél a PATH nem változik. A parancs helye: %1
hu.PathFailed=A PATH-ot nem sikerült módosítani. A parancs helye: %1
#endif
#if FileExists(CompilerPath + "Languages\Italian.isl")
it.AddToPath=Aggiungi il comando ddc al PATH, così assistenti IA e terminali lo trovano
it.PathRestart=Riavvia l'assistente IA o il terminale già aperto perché trovi ddc.
it.PathOther=Nel PATH viene prima un altro ddc: %1
it.PathAllUsers=Per tutti gli utenti il PATH non viene modificato. Il comando si trova in: %1
it.PathFailed=Impossibile modificare il PATH. Il comando si trova in: %1
#endif
#if FileExists(CompilerPath + "Languages\Japanese.isl")
ja.AddToPath=AIアシスタントやターミナルから使えるように、ddcコマンドをPATHに追加する
ja.PathRestart=起動中のAIアシスタントやターミナルは、ddcを見つけられるように再起動してください。
ja.PathOther=PATHでは別のddcが優先されます: %1
ja.PathAllUsers=すべてのユーザー向けではPATHを変更しません。コマンドの場所: %1
ja.PathFailed=PATHを変更できませんでした。コマンドの場所: %1
#endif
#if FileExists(CompilerPath + "Languages\Korean.isl")
ko.AddToPath=AI 도우미와 터미널이 찾을 수 있도록 ddc 명령을 PATH에 추가
ko.PathRestart=이미 열려 있는 AI 도우미나 터미널은 다시 시작해야 ddc를 찾습니다.
ko.PathOther=PATH에서 다른 ddc가 먼저 실행됩니다: %1
ko.PathAllUsers=모든 사용자용 설치에서는 PATH를 바꾸지 않습니다. 명령 위치: %1
ko.PathFailed=PATH를 바꾸지 못했습니다. 명령 위치: %1
#endif
#if FileExists(CompilerPath + "Languages\Dutch.isl")
nl.AddToPath=De opdracht ddc aan PATH toevoegen, zodat AI-assistenten en terminals hem vinden
nl.PathRestart=Start een geopende AI-assistent of terminal opnieuw, zodat die ddc vindt.
nl.PathOther=Een andere ddc staat eerder in PATH: %1
nl.PathAllUsers=Voor alle gebruikers wordt PATH niet gewijzigd. De opdracht staat hier: %1
nl.PathFailed=PATH kon niet worden gewijzigd. De opdracht staat hier: %1
#endif
#if FileExists(CompilerPath + "Languages\Norwegian.isl")
no.AddToPath=Legg kommandoen ddc til i PATH, slik at KI-assistenter og terminaler finner den
no.PathRestart=Start en åpen KI-assistent eller terminal på nytt, slik at den finner ddc.
no.PathOther=En annen ddc kommer først i PATH: %1
no.PathAllUsers=PATH endres ikke ved installasjon for alle brukere. Kommandoen ligger her: %1
no.PathFailed=PATH kunne ikke endres. Kommandoen ligger her: %1
#endif
#if FileExists(CompilerPath + "Languages\Polish.isl")
pl.AddToPath=Dodaj polecenie ddc do PATH, aby asystenci AI i terminale mogli je znaleźć
pl.PathRestart=Uruchom ponownie otwartego asystenta AI lub terminal, aby znalazł ddc.
pl.PathOther=W PATH wcześniej jest inny ddc: %1
pl.PathAllUsers=Dla wszystkich użytkowników PATH się nie zmienia. Polecenie jest tutaj: %1
pl.PathFailed=Nie udało się zmienić PATH. Polecenie jest tutaj: %1
#endif
#if FileExists(CompilerPath + "Languages\Portuguese.isl")
pt.AddToPath=Adicionar o comando ddc ao PATH para que os assistentes de IA e os terminais o encontrem
pt.PathRestart=Reinicie o assistente de IA ou o terminal já aberto para que encontre o ddc.
pt.PathOther=Outro ddc aparece primeiro no PATH: %1
pt.PathAllUsers=Para todos os utilizadores o PATH não é alterado. O comando está em: %1
pt.PathFailed=Não foi possível alterar o PATH. O comando está em: %1
#endif
#if FileExists(CompilerPath + "Languages\BrazilianPortuguese.isl")
ptbr.AddToPath=Adicionar o comando ddc ao PATH para que assistentes de IA e terminais o encontrem
ptbr.PathRestart=Reinicie o assistente de IA ou o terminal já aberto para que ele encontre o ddc.
ptbr.PathOther=Outro ddc vem antes no PATH: %1
ptbr.PathAllUsers=Para todos os usuários o PATH não é alterado. O comando está em: %1
ptbr.PathFailed=Não foi possível alterar o PATH. O comando está em: %1
#endif
#if FileExists(CompilerPath + "Languages\Russian.isl")
ru.AddToPath=Добавить команду ddc в PATH, чтобы её находили ИИ-ассистенты и терминалы
ru.PathRestart=Перезапустите открытый ИИ-ассистент или терминал, чтобы он нашёл ddc.
ru.PathOther=Раньше в PATH стоит другой ddc: %1
ru.PathAllUsers=Для всех пользователей PATH не меняется. Команда находится здесь: %1
ru.PathFailed=Не удалось изменить PATH. Команда находится здесь: %1
#endif
#if FileExists(CompilerPath + "Languages\Swedish.isl")
sv.AddToPath=Lägg till kommandot ddc i PATH så att AI-assistenter och terminaler hittar det
sv.PathRestart=Starta om en öppen AI-assistent eller terminal så att den hittar ddc.
sv.PathOther=En annan ddc kommer först i PATH: %1
sv.PathAllUsers=PATH ändras inte vid installation för alla användare. Kommandot finns här: %1
sv.PathFailed=PATH kunde inte ändras. Kommandot finns här: %1
#endif
#if FileExists(CompilerPath + "Languages\Thai.isl")
th.AddToPath=เพิ่มคำสั่ง ddc ลงใน PATH เพื่อให้ผู้ช่วย AI และเทอร์มินัลค้นหาเจอ
th.PathRestart=เริ่มผู้ช่วย AI หรือเทอร์มินัลที่เปิดอยู่ใหม่ เพื่อให้หา ddc เจอ
th.PathOther=มี ddc อื่นอยู่ก่อนใน PATH: %1
th.PathAllUsers=การติดตั้งสำหรับผู้ใช้ทุกคนจะไม่แก้ไข PATH คำสั่งอยู่ที่: %1
th.PathFailed=ไม่สามารถแก้ไข PATH ได้ คำสั่งอยู่ที่: %1
#endif
#if FileExists(CompilerPath + "Languages\Turkish.isl")
tr.AddToPath=Yapay zekâ yardımcıları ve uçbirimler bulabilsin diye ddc komutunu PATH'e ekle
tr.PathRestart=Açık olan yapay zekâ yardımcısını veya uçbirimi ddc'yi bulması için yeniden başlatın.
tr.PathOther=PATH içinde önce başka bir ddc geliyor: %1
tr.PathAllUsers=Tüm kullanıcılar için kurulumda PATH değiştirilmez. Komutun yeri: %1
tr.PathFailed=PATH değiştirilemedi. Komutun yeri: %1
#endif
#if FileExists(CompilerPath + "Languages\Ukrainian.isl")
uk.AddToPath=Додати команду ddc до PATH, щоб її знаходили ШІ-асистенти та термінали
uk.PathRestart=Перезапустіть відкритий ШІ-асистент або термінал, щоб він знайшов ddc.
uk.PathOther=Раніше в PATH стоїть інший ddc: %1
uk.PathAllUsers=Для всіх користувачів PATH не змінюється. Команда тут: %1
uk.PathFailed=Не вдалося змінити PATH. Команда тут: %1
#endif
#if FileExists(CompilerPath + "Languages\Uzbek.isl")
uz.AddToPath=AI yordamchilari va terminallar topishi uchun ddc buyrug‘ini PATH ga qo‘shish
uz.PathRestart=Ochiq turgan AI yordamchisi yoki terminal ddc ni topishi uchun uni qayta ishga tushiring.
uz.PathOther=PATH da boshqa ddc oldinroq turibdi: %1
uz.PathAllUsers=Barcha foydalanuvchilar uchun PATH o‘zgartirilmaydi. Buyruq joyi: %1
uz.PathFailed=PATH ni o‘zgartirib bo‘lmadi. Buyruq joyi: %1
#endif
#if FileExists(CompilerPath + "Languages\ChineseSimplified.isl")
zh.AddToPath=将 ddc 命令添加到 PATH，以便 AI 助手和终端能找到它
zh.PathRestart=请重新启动已打开的 AI 助手或终端，使其能找到 ddc。
zh.PathOther=PATH 中有另一个 ddc 排在前面：%1
zh.PathAllUsers=为所有用户安装时不修改 PATH。命令位于：%1
zh.PathFailed=无法修改 PATH。命令位于：%1
#endif
CheckUpdates=Tell me about new versions (asks GitHub at most once a day)
#if FileExists(CompilerPath + "Languages\Arabic.isl")
ar.CheckUpdates=أعلمني بالإصدارات الجديدة (يسأل GitHub مرة واحدة في اليوم على الأكثر)
#endif
#if FileExists(CompilerPath + "Languages\Bulgarian.isl")
bg.CheckUpdates=Уведомявай ме за нови версии (пита GitHub най-много веднъж дневно)
#endif
#if FileExists(CompilerPath + "Languages\Czech.isl")
cs.CheckUpdates=Upozorňovat na nové verze (dotaz na GitHub nejvýše jednou denně)
#endif
#if FileExists(CompilerPath + "Languages\Danish.isl")
da.CheckUpdates=Fortæl mig om nye versioner (spørger GitHub højst én gang om dagen)
#endif
#if FileExists(CompilerPath + "Languages\German.isl")
de.CheckUpdates=Über neue Versionen informieren (fragt höchstens einmal am Tag bei GitHub nach)
#endif
#if FileExists(CompilerPath + "Languages\Spanish.isl")
es.CheckUpdates=Avisarme de nuevas versiones (consulta GitHub como máximo una vez al día)
#endif
#if FileExists(CompilerPath + "Languages\Finnish.isl")
fi.CheckUpdates=Kerro uusista versioista (kysyy GitHubilta enintään kerran päivässä)
#endif
#if FileExists(CompilerPath + "Languages\French.isl")
fr.CheckUpdates=Me signaler les nouvelles versions (interroge GitHub au plus une fois par jour)
#endif
#if FileExists(CompilerPath + "Languages\Hebrew.isl")
he.CheckUpdates=עדכנו אותי על גרסאות חדשות (פנייה ל-GitHub לכל היותר פעם ביום)
#endif
#if FileExists(CompilerPath + "Languages\Hungarian.isl")
hu.CheckUpdates=Értesítsen az új verziókról (legfeljebb naponta egyszer kérdezi le a GitHubot)
#endif
#if FileExists(CompilerPath + "Languages\Italian.isl")
it.CheckUpdates=Avvisami delle nuove versioni (interroga GitHub al massimo una volta al giorno)
#endif
#if FileExists(CompilerPath + "Languages\Japanese.isl")
ja.CheckUpdates=新しいバージョンを通知する（GitHubへの確認は多くても1日1回）
#endif
#if FileExists(CompilerPath + "Languages\Korean.isl")
ko.CheckUpdates=새 버전 알림 받기(GitHub 확인은 하루에 최대 한 번)
#endif
#if FileExists(CompilerPath + "Languages\Dutch.isl")
nl.CheckUpdates=Meld nieuwe versies (vraagt hooguit eenmaal per dag bij GitHub)
#endif
#if FileExists(CompilerPath + "Languages\Norwegian.isl")
no.CheckUpdates=Si fra om nye versjoner (spør GitHub høyst én gang om dagen)
#endif
#if FileExists(CompilerPath + "Languages\Polish.isl")
pl.CheckUpdates=Informuj o nowych wersjach (pyta GitHub najwyżej raz dziennie)
#endif
#if FileExists(CompilerPath + "Languages\Portuguese.isl")
pt.CheckUpdates=Avisar-me de novas versões (consulta o GitHub no máximo uma vez por dia)
#endif
#if FileExists(CompilerPath + "Languages\BrazilianPortuguese.isl")
ptbr.CheckUpdates=Avisar sobre novas versões (consulta o GitHub no máximo uma vez por dia)
#endif
#if FileExists(CompilerPath + "Languages\Russian.isl")
ru.CheckUpdates=Сообщать о новых версиях (запрос к GitHub не чаще раза в день)
#endif
#if FileExists(CompilerPath + "Languages\Swedish.isl")
sv.CheckUpdates=Berätta om nya versioner (frågar GitHub högst en gång om dagen)
#endif
#if FileExists(CompilerPath + "Languages\Thai.isl")
th.CheckUpdates=แจ้งเมื่อมีเวอร์ชันใหม่ (ถาม GitHub ไม่เกินวันละครั้ง)
#endif
#if FileExists(CompilerPath + "Languages\Turkish.isl")
tr.CheckUpdates=Yeni sürümleri bildir (GitHub'a günde en fazla bir kez sorar)
#endif
#if FileExists(CompilerPath + "Languages\Ukrainian.isl")
uk.CheckUpdates=Повідомляти про нові версії (запит до GitHub не частіше ніж раз на день)
#endif
#if FileExists(CompilerPath + "Languages\Uzbek.isl")
uz.CheckUpdates=Yangi versiyalar haqida xabar berish (GitHub’dan kuniga ko‘pi bilan bir marta so‘raydi)
#endif
#if FileExists(CompilerPath + "Languages\ChineseSimplified.isl")
zh.CheckUpdates=有新版本时通知我（每天最多向 GitHub 查询一次）
#endif

[Tasks]
Name: assoc; Description: "{cm:AssocFileExtension,OpenConstructionDesign,.ddc}"
; the starting value of "Check for updates"; unattended: /UPDATECHECK=0 or =1, else nothing is written
Name: updates; Description: "{cm:CheckUpdates}"
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
; the user's own PATH only; an update keeps the earlier choice, a new task is ticked once
Name: addpath; Description: "{cm:AddToPath}"; Check: not IsAdminInstallMode

[Files]
Source: "{#SourceDir}\ddc-app.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\ddc.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\NOTICE"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\AGENTS.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\THIRD_PARTY_LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\DATA_LICENSES.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{autoprograms}\OpenConstructionDesign"; Filename: "{app}\ddc-app.exe"
Name: "{autoprograms}\{cm:UninstallProgram,OpenConstructionDesign}"; Filename: "{uninstallexe}"
Name: "{userdesktop}\OpenConstructionDesign"; Filename: "{app}\ddc-app.exe"; Tasks: desktopicon; Check: not IsAdminInstallMode
Name: "{commondesktop}\OpenConstructionDesign"; Filename: "{app}\ddc-app.exe"; Tasks: desktopicon; Check: IsAdminInstallMode

[UninstallDelete]
Type: files; Name: "{app}\update-default.txt"

[InstallDelete]
; the English name of earlier versions, else two uninstall entries stay in another language
Type: files; Name: "{autoprograms}\Uninstall OpenConstructionDesign.lnk"

[Registry]
Root: HKA; Subkey: "Software\Classes\.ddc"; ValueType: string; ValueData: "OpenConstructionDesign.Project"; Flags: uninsdeletevalue uninsdeletekeyifempty; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\OpenConstructionDesign.Project"; ValueType: string; ValueData: "OpenConstructionDesign project"; Flags: uninsdeletekey; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\OpenConstructionDesign.Project\DefaultIcon"; ValueType: string; ValueData: "{app}\ddc-app.exe,0"; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\OpenConstructionDesign.Project\shell\open\command"; ValueType: string; ValueData: """{app}\ddc-app.exe"" ""%1"""; Tasks: assoc

[Run]
Filename: "{app}\ddc-app.exe"; Description: "{cm:LaunchProgram,OpenConstructionDesign}"; Flags: nowait postinstall skipifsilent

[Code]
const
  EnvKey = 'Environment';
  OurKey = 'Software\DataDrivenConstruction\OpenConstructionDesign\Installer';
  // the longest value Windows gives a program
  MaxValue = 32767;

var
  PathFailed: Boolean;

function RegGetValueKind(Root: DWORD; SubKey, ValueName: String; Flags: DWORD; var Kind: DWORD; Data: DWORD; var Size: DWORD): Longint;
  external 'RegGetValueW@advapi32.dll stdcall';
function ExpandEnv(Source: String; Target: String; Size: DWORD): DWORD;
  external 'ExpandEnvironmentStringsW@kernel32.dll stdcall';
function CompareOrdinal(A: String; LenA: Integer; B: String; LenB: Integer; IgnoreCase: Longint): Integer;
  external 'CompareStringOrdinal@kernel32.dll stdcall';

// one folder, however a PATH element writes it.
// No Trim or Lowercase here: they lose letters outside the Windows code page
function Folder(S: String): String;
var
  Buf: String;
  N: DWORD;
begin
  while Copy(S, 1, 1) = ' ' do Delete(S, 1, 1);
  while (S <> '') and (S[Length(S)] = ' ') do Delete(S, Length(S), 1);
  S := RemoveQuotes(S);
  if Pos('%', S) > 0 then begin
    SetLength(Buf, MaxValue);
    N := ExpandEnv(S, Buf, MaxValue);
    if (N > 0) and (N <= MaxValue) then S := Copy(Buf, 1, N - 1);
  end;
  Result := RemoveBackslashUnlessRoot(S);
end;

// without regard to case, the way Windows compares file names
function SameFolder(A, B: String): Boolean;
begin
  // 2 is CSTR_EQUAL
  Result := CompareOrdinal(Folder(A), -1, Folder(B), -1, 1) = 2;
end;

// takes the first element off Rest and says where it began in the whole value
function NextElement(var Rest: String; var Start: Integer; var Element: String): Boolean;
var
  P: Integer;
begin
  Result := Rest <> '';
  if not Result then exit;
  Start := Start + Length(Element) + 1;
  P := Pos(';', Rest);
  if P = 0 then P := Length(Rest) + 1;
  Element := Copy(Rest, 1, P - 1);
  Delete(Rest, 1, P);
end;

// 0 no value, 1 REG_SZ, 2 REG_EXPAND_SZ, -1 leave it alone
function ReadUserPath(var Value: String): Integer;
var
  Kind, Size: DWORD;
  Code: Longint;
begin
  Value := '';
  Kind := 0;
  Size := 0;
  // HKEY_CURRENT_USER; any type, not expanded
  Code := RegGetValueKind($80000001, EnvKey, 'Path', $1000FFFF, Kind, 0, Size);
  Result := -1;
  if Code = 2 then Result := 0
  else if (Code = 0) and ((Kind = 1) or (Kind = 2)) then
    if RegQueryStringValue(HKCU, EnvKey, 'Path', Value) then Result := Kind;
end;

function PutUserPath(Value: String; Kind: Integer): Boolean;
begin
  if Kind = 1 then Result := RegWriteStringValue(HKCU, EnvKey, 'Path', Value)
  else Result := RegWriteExpandStringValue(HKCU, EnvKey, 'Path', Value);
end;

// writes and reads back; the old value returns when what stands there is not what was meant
function WriteUserPath(Value: String; Kind: Integer; Old: String; OldKind: Integer): Boolean;
var
  Seen: String;
begin
  Result := PutUserPath(Value, Kind) and (ReadUserPath(Seen) = Kind) and (Seen = Value);
  if Result then exit;
  if OldKind = 0 then RegDeleteValue(HKCU, EnvKey, 'Path') else PutUserPath(Old, OldKind);
  Log('PATH left as it was: the new value could not be written');
end;

procedure ForgetPathEntry();
begin
  RegDeleteKeyIncludingSubkeys(HKCU, OurKey);
  RegDeleteKeyIfEmpty(HKCU, 'Software\DataDrivenConstruction\OpenConstructionDesign');
  RegDeleteKeyIfEmpty(HKCU, 'Software\DataDrivenConstruction');
end;

// takes out only the element this installer wrote
procedure RemovePathEntry();
var
  Entry, Value, Rest, Element, NewValue: String;
  Kind, Start: Integer;
  Made: Cardinal;
begin
  if not RegQueryStringValue(HKCU, OurKey, 'PathEntry', Entry) then exit;
  if not RegQueryDWordValue(HKCU, OurKey, 'PathMade', Made) then Made := 0;
  Kind := ReadUserPath(Value);
  if Kind < 0 then begin
    Log('PATH left as it was: it cannot be read');
    exit;
  end;
  Rest := Value;
  Start := 0;
  Element := '';
  while NextElement(Rest, Start, Element) do
    if Element = Entry then begin
      NewValue := Value;
      if Start + Length(Element) <= Length(Value) then Delete(NewValue, Start, Length(Element) + 1)
      else if Start > 1 then Delete(NewValue, Start - 1, Length(Element) + 1)
      else NewValue := '';
      if (NewValue = '') and (Made = 1) then RegDeleteValue(HKCU, EnvKey, 'Path')
      else if not WriteUserPath(NewValue, Kind, Value, Kind) then exit;
      break;
    end;
  ForgetPathEntry();
end;

// False when the folder could not be added
function AddPathEntry(Dir: String): Boolean;
var
  Value, Rest, Element, NewValue: String;
  Kind, NewKind, Start: Integer;
begin
  Result := False;
  Kind := ReadUserPath(Value);
  if Kind < 0 then begin
    Log('PATH left as it was: it cannot be read');
    exit;
  end;
  Rest := Value;
  Start := 0;
  Element := '';
  while NextElement(Rest, Start, Element) do
    if (Element <> '') and SameFolder(Element, Dir) then begin
      Result := True;
      exit;
    end;
  if Value = '' then NewValue := Dir
  else if Value[Length(Value)] = ';' then NewValue := Value + Dir + ';'
  else NewValue := Value + ';' + Dir;
  if (Pos(';', Dir) > 0) or (Length(NewValue) >= MaxValue) then begin
    Log('PATH left as it was: the folder cannot be added whole');
    exit;
  end;
  if Kind = 0 then NewKind := 2 else NewKind := Kind;
  // the record first: a setup cut off in between must not leave an entry nobody removes
  RegWriteStringValue(HKCU, OurKey, 'PathEntry', Dir);
  RegWriteDWordValue(HKCU, OurKey, 'PathMade', Ord(Kind = 0));
  Result := WriteUserPath(NewValue, NewKind, Value, Kind);
  if not Result then ForgetPathEntry();
end;

// the folder of a ddc that a new program finds before ours: machine PATH first, then the user's
function OtherDdc(Dir: String): String;
var
  All, User, Rest, Element, F: String;
  Start: Integer;
begin
  Result := '';
  if not RegQueryStringValue(HKLM, 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment', 'Path', All) then All := '';
  if ReadUserPath(User) > 0 then All := All + ';' + User;
  Rest := All;
  Start := 0;
  Element := '';
  while NextElement(Rest, Start, Element) do begin
    F := Folder(Element);
    if SameFolder(Element, Dir) then exit;
    if (F <> '') and (FileExists(AddBackslash(F) + 'ddc.exe') or FileExists(AddBackslash(F) + 'ddc.cmd')
      or FileExists(AddBackslash(F) + 'ddc.bat') or FileExists(AddBackslash(F) + 'ddc.com')) then begin
      Result := RemoveQuotes(Element);
      exit;
    end;
  end;
end;

procedure PathStep(CurStep: TSetupStep);
var
  Entry, Other: String;
begin
  if (CurStep <> ssPostInstall) or IsAdminInstallMode then exit;
  if RegQueryStringValue(HKCU, OurKey, 'PathEntry', Entry) then
    if not WizardIsTaskSelected('addpath') or not SameFolder(Entry, ExpandConstant('{app}')) then RemovePathEntry();
  if not WizardIsTaskSelected('addpath') then exit;
  PathFailed := not AddPathEntry(ExpandConstant('{app}'));
  if PathFailed then exit;
  Other := OtherDdc(ExpandConstant('{app}'));
  if Other <> '' then Log('another ddc comes first: ' + Other);
end;

// The path stands in its own box: a label cannot break a long folder name and would cut it off.
// The box can be selected and copied.
procedure FinishPage(CurPageID: Integer);
var
  Note, Shown, Other: String;
  Bottom, Below: Integer;
  Box: TNewMemo;
begin
  if CurPageID <> wpFinished then exit;
  Note := '';
  Shown := '';
  if IsAdminInstallMode or PathFailed then begin
    if IsAdminInstallMode then Note := FmtMessage(CustomMessage('PathAllUsers'), [''])
    else Note := FmtMessage(CustomMessage('PathFailed'), ['']);
    Shown := ExpandConstant('{app}\ddc.exe');
  end else if WizardIsTaskSelected('addpath') then begin
    Note := CustomMessage('PathRestart');
    Other := OtherDdc(ExpandConstant('{app}'));
    if Other <> '' then begin
      Note := Note + #13#10 + FmtMessage(CustomMessage('PathOther'), ['']);
      Shown := Other;
    end;
  end;
  if Note = '' then exit;
  WizardForm.FinishedLabel.Caption := WizardForm.FinishedLabel.Caption + #13#10 + #13#10 + Note;
  WizardForm.FinishedLabel.AdjustHeight;
  Below := WizardForm.FinishedLabel.Top + WizardForm.FinishedLabel.Height;
  if Shown <> '' then begin
    Box := TNewMemo.Create(WizardForm);
    Box.Parent := WizardForm.FinishedLabel.Parent;
    Box.SetBounds(WizardForm.FinishedLabel.Left, Below + ScaleY(4), WizardForm.FinishedLabel.Width, ScaleY(46));
    Box.ReadOnly := True;
    Box.WantReturns := False;
    Box.Text := Shown;
    Below := Box.Top + Box.Height;
  end;
  Bottom := WizardForm.RunList.Top + WizardForm.RunList.Height;
  WizardForm.RunList.Top := Below + ScaleY(10);
  WizardForm.RunList.Height := Bottom - WizardForm.RunList.Top;
end;

// what the box showed as the person's present setting, and whether the page was built
var
  UpdatesWere, UpdatesShown: Boolean;

// the `freq` of a settings file of the program; '' without one
function FreqIn(FileName: String): String;
var
  Lines: TArrayOfString;
  I, P: Integer;
begin
  Result := '';
  if not LoadStringsFromFile(FileName, Lines) then exit;
  for I := 0 to GetArrayLength(Lines) - 1 do begin
    P := Pos('freq=', Lines[I]);
    if P > 0 then begin
      Result := Copy(Lines[I], P + 5, 20);
      exit;
    end;
  end;
end;

// the person's own choice where there is one, else the starting value already installed, else on.
// For all users the account that runs the setup is not the one that will run the program
function UpdatesAreOn(): Boolean;
var
  Own: String;
begin
  Own := ExpandConstant('{userappdata}\ddc-editor\');
  if not IsAdminInstallMode and FileExists(Own + 'update_ask.txt') then
    Result := FreqIn(Own + 'update.txt') <> 'never'
  else
    Result := FreqIn(ExpandConstant('{app}\update-default.txt')) <> 'never';
end;

procedure TickUpdates(Ticked: Boolean);
var
  I: Integer;
begin
  for I := 0 to WizardForm.TasksList.Items.Count - 1 do
    if WizardForm.TasksList.ItemCaption[I] = CustomMessage('CheckUpdates') then
      WizardForm.TasksList.Checked[I] := Ticked;
end;

procedure UpdatesPage(CurPageID: Integer);
var
  Asked: String;
  Ticked: Boolean;
begin
  if (CurPageID <> wpSelectTasks) or UpdatesShown or WizardSilent() then exit;
  UpdatesShown := True;
  UpdatesWere := UpdatesAreOn();
  Ticked := UpdatesWere;
  Asked := ExpandConstant('{param:UPDATECHECK|}');
  if Asked = '0' then Ticked := False;
  if Asked = '1' then Ticked := True;
  TickUpdates(Ticked);
  if Ticked then Log('update check box: ticked') else Log('update check box: not ticked');
end;

function FreqLine(Ticked: Boolean): String;
begin
  if Ticked then Result := 'freq=startup' else Result := 'freq=never';
end;

// only the `freq` line changes: the skipped version and the program's notes stay
procedure SetFreqIn(FileName, Line: String);
var
  Lines: TArrayOfString;
  I, N: Integer;
  Found: Boolean;
begin
  if not LoadStringsFromFile(FileName, Lines) then SetArrayLength(Lines, 0);
  N := GetArrayLength(Lines);
  Found := False;
  for I := 0 to N - 1 do
    if Pos('freq=', Lines[I]) = 1 then begin
      Lines[I] := Line;
      Found := True;
    end;
  if not Found then begin
    SetArrayLength(Lines, N + 1);
    Lines[N] := Line;
  end;
  SaveStringsToFile(FileName, Lines, False);
end;

// the starting value beside the program; the person's own files only when they changed the box
procedure SaveUpdateChoice();
var
  Asked, Own: String;
  Ticked: Boolean;
begin
  if WizardSilent() then begin
    Asked := ExpandConstant('{param:UPDATECHECK|}');
    if (Asked <> '0') and (Asked <> '1') then exit;
    Ticked := Asked = '1';
  end else begin
    if not UpdatesShown then exit;
    Ticked := WizardIsTaskSelected('updates');
  end;
  if not SaveStringToFile(ExpandConstant('{app}\update-default.txt'), FreqLine(Ticked) + #13#10, False) then
    Log('update-default.txt could not be written');
  if WizardSilent() or IsAdminInstallMode or (Ticked = UpdatesWere) then exit;
  Own := ExpandConstant('{userappdata}\ddc-editor\');
  ForceDirectories(Own);
  SetFreqIn(Own + 'update.txt', FreqLine(Ticked));
  SaveStringToFile(Own + 'update_ask.txt', '1' + #10, False);
end;

// the update check and PATH each keep their own early exits
procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then SaveUpdateChoice();
  PathStep(CurStep);
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  UpdatesPage(CurPageID);
  FinishPage(CurPageID);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Entry: String;
begin
  if (CurUninstallStep <> usPostUninstall) or IsAdminInstallMode then exit;
  if RegQueryStringValue(HKCU, OurKey, 'PathEntry', Entry) then
    if SameFolder(Entry, ExpandConstant('{app}')) then RemovePathEntry();
end;

// Windows does not let a running program file be opened for writing
function Locked(Path: String): Boolean;
var
  F: TFileStream;
begin
  Result := False;
  if not FileExists(Path) then exit;
  try
    F := TFileStream.Create(Path, fmOpenReadWrite or fmShareDenyNone);
    F.Free;
  except
    Result := True;
  end;
end;

function AppRunning(): Boolean;
begin
  Result := Locked(ExpandConstant('{app}\ddc-app.exe')) or Locked(ExpandConstant('{app}\ddc.exe'));
end;

// asks until the program is closed; False when the user gives up. A silent run never waits for an answer
function WaitUntilClosed(Text: String; Silent: Boolean): Boolean;
begin
  Result := True;
  while Result and AppRunning() do
    if Silent then Result := False
    else Result := SuppressibleMsgBox(Text, mbError, MB_OKCANCEL, IDCANCEL) = IDOK;
end;

// nothing has been copied yet when this returns a text: the installation stops whole
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Text: String;
begin
  Result := '';
  Text := FmtMessage(SetupMessage(msgSetupAppRunningError), ['OpenConstructionDesign']);
  if not WaitUntilClosed(Text, WizardSilent()) then Result := Text;
end;

function InitializeUninstall(): Boolean;
begin
  Result := WaitUntilClosed(FmtMessage(SetupMessage(msgUninstallAppRunningError), ['OpenConstructionDesign']), UninstallSilent());
end;
