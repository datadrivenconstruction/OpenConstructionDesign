// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The parts of the AI path that do not depend on the model's language skill, in ten languages
//! (en, de, es, fr, ar, ja, zh, ru, pt, hi): a request names its subject in the person's own words
//! and the tool group for it is offered at once, however the text is spelled or encoded.

use ddc_ai::toolset::{fold_text, intent_groups};

/// (group the request must load, language, request, topic); the delivery words load the
/// drawings group while the generator tools are off, which holds `deliver_project` back
const REQUESTS: &[(&str, &str, &str, &str)] = &[
    ("mep", "en", "route a supply duct and add a sprinkler and sockets and lighting", "mep"),
    ("mep", "de", "Lüftungskanal verlegen, Sprinkler, Steckdosen und Beleuchtung hinzufügen", "mep"),
    ("mep", "es", "traza un conducto de ventilación, añade rociadores, enchufes e iluminación", "mep"),
    ("mep", "fr", "tire une gaine de ventilation, ajoute sprinklers, prises et éclairage", "mep"),
    ("mep", "ar", "مد قناة تهوية وأضف رشاشات ومقابس وإضاءة", "mep"),
    ("mep", "ja", "ダクトを配管し、スプリンクラー、コンセント、照明を追加", "mep"),
    ("mep", "zh", "布置风管，添加喷淋头、插座和照明", "mep"),
    ("mep", "ru", "\u{43f}\u{440}\u{43e}\u{432}\u{435}\u{434}\u{438} \u{432}\u{43e}\u{437}\u{434}\u{443}\u{445}\u{43e}\u{432}\u{43e}\u{434}, \u{434}\u{43e}\u{431}\u{430}\u{432}\u{44c} \u{441}\u{43f}\u{440}\u{438}\u{43d}\u{43a}\u{43b}\u{435}\u{440}\u{44b}, \u{440}\u{43e}\u{437}\u{435}\u{442}\u{43a}\u{438} \u{438} \u{43e}\u{441}\u{432}\u{435}\u{449}\u{435}\u{43d}\u{438}\u{435}", "mep"),
    ("mep", "pt", "trace um duto de ventilação, adicione sprinklers, tomadas e iluminação", "mep"),
    ("mep", "hi", "वेंटिलेशन डक्ट बिछाएं, स्प्रिंकलर, सॉकेट और प्रकाश जोड़ें", "mep"),
    ("mep", "en", "plumbing pipes and radiators heating", "mep2"),
    ("mep", "de", "Wasserleitungen und Heizkörper Heizung", "mep2"),
    ("mep", "es", "tuberías de fontanería y radiadores calefacción", "mep2"),
    ("mep", "fr", "tuyaux de plomberie et radiateurs chauffage", "mep2"),
    ("mep", "ar", "أنابيب السباكة والمشعات والتدفئة", "mep2"),
    ("mep", "ja", "給排水管と暖房", "mep2"),
    ("mep", "zh", "给排水管道和暖气散热器", "mep2"),
    ("mep", "ru", "\u{442}\u{440}\u{443}\u{431}\u{44b} \u{432}\u{43e}\u{434}\u{43e}\u{441}\u{43d}\u{430}\u{431}\u{436}\u{435}\u{43d}\u{438}\u{44f} \u{438} \u{440}\u{430}\u{434}\u{438}\u{430}\u{442}\u{43e}\u{440}\u{44b} \u{43e}\u{442}\u{43e}\u{43f}\u{43b}\u{435}\u{43d}\u{438}\u{44f}", "mep2"),
    ("mep", "pt", "tubulações hidráulicas e radiadores aquecimento", "mep2"),
    ("mep", "hi", "प्लंबिंग पाइप और हीटिंग रेडिएटर", "mep2"),
    ("modify", "en", "move the wall, copy it, rotate and mirror", "modify"),
    ("modify", "de", "verschiebe die Wand, kopiere sie, drehe und spiegle", "modify"),
    ("modify", "es", "mueve el muro, cópialo, gíralo y espéjalo", "modify"),
    ("modify", "fr", "déplace le mur, copie-le, pivote et miroir", "modify"),
    ("modify", "ar", "حرّك الجدار وانسخه وأدره وانعكاس", "modify"),
    ("modify", "ja", "壁を移動、コピー、回転、ミラー", "modify"),
    ("modify", "zh", "移动墙，复制，旋转，镜像", "modify"),
    ("modify", "ru", "\u{43f}\u{435}\u{440}\u{435}\u{434}\u{432}\u{438}\u{43d}\u{44c} \u{441}\u{442}\u{435}\u{43d}\u{443}, \u{441}\u{43a}\u{43e}\u{43f}\u{438}\u{440}\u{443}\u{439}, \u{43f}\u{43e}\u{432}\u{435}\u{440}\u{43d}\u{438}, \u{437}\u{435}\u{440}\u{43a}\u{430}\u{43b}\u{44c}\u{43d}\u{43e}", "modify"),
    ("modify", "pt", "mova a parede, copie, gire e espelhe", "modify"),
    ("modify", "hi", "दीवार को हटाएं, कॉपी करें, घुमाएं, मिरर करें", "modify"),
    ("shape", "en", "add a new level at 3 m", "level"),
    ("shape", "de", "neue Ebene bei 3 m anlegen", "level"),
    ("shape", "es", "añade un nuevo nivel a 3 m", "level"),
    ("shape", "fr", "ajoute un nouveau niveau à 3 m", "level"),
    ("shape", "ar", "أضف مستوى جديد على ارتفاع 3 م", "level"),
    ("shape", "ja", "新しいレベルを3mに追加", "level"),
    ("shape", "zh", "在3米处添加新标高", "level"),
    ("shape", "ru", "\u{434}\u{43e}\u{431}\u{430}\u{432}\u{44c} \u{43d}\u{43e}\u{432}\u{44b}\u{439} \u{443}\u{440}\u{43e}\u{432}\u{435}\u{43d}\u{44c} \u{43d}\u{430} 3 \u{43c}", "level"),
    ("shape", "pt", "adicione um novo nível a 3 m", "level"),
    ("shape", "hi", "3 मीटर पर नया स्तर जोड़ें", "level"),
    ("drawings", "en", "create a drawing sheet with a section and dimensions", "drawings"),
    ("drawings", "de", "Zeichnung mit Schnitt und Bemaßung erstellen", "drawings"),
    ("drawings", "es", "crea una lámina con sección y cotas", "drawings"),
    ("drawings", "fr", "crée une planche avec coupe et cotes", "drawings"),
    ("drawings", "ar", "أنشئ لوحة رسم مع مقطع وأبعاد", "drawings"),
    ("drawings", "ja", "図面シートに断面と寸法を作成", "drawings"),
    ("drawings", "zh", "创建图纸，包含剖面和尺寸标注", "drawings"),
    ("drawings", "ru", "\u{441}\u{43e}\u{437}\u{434}\u{430}\u{439} \u{447}\u{435}\u{440}\u{442}\u{451}\u{436} \u{441} \u{440}\u{430}\u{437}\u{440}\u{435}\u{437}\u{43e}\u{43c} \u{438} \u{440}\u{430}\u{437}\u{43c}\u{435}\u{440}\u{430}\u{43c}\u{438}", "drawings"),
    ("drawings", "pt", "crie uma prancha com corte e cotas", "drawings"),
    ("drawings", "hi", "सेक्शन और आयामों के साथ ड्राइंग शीट बनाएं", "drawings"),
    ("drawings", "en", "export to IFC and PDF", "delivery"),
    ("drawings", "de", "als IFC und PDF exportieren", "delivery"),
    ("drawings", "es", "exporta a IFC y PDF", "delivery"),
    ("drawings", "fr", "exporte en IFC et PDF", "delivery"),
    ("drawings", "ar", "صدّر إلى IFC و PDF", "delivery"),
    ("drawings", "ja", "IFCとPDFに書き出し", "delivery"),
    ("drawings", "zh", "导出为IFC和PDF", "delivery"),
    ("drawings", "ru", "\u{44d}\u{43a}\u{441}\u{43f}\u{43e}\u{440}\u{442}\u{438}\u{440}\u{443}\u{439} \u{432} IFC \u{438} PDF", "delivery"),
    ("drawings", "pt", "exporte para IFC e PDF", "delivery"),
    ("drawings", "hi", "IFC और PDF में निर्यात करें", "delivery"),
    ("data", "en", "schedule of doors and clash check", "data"),
    ("data", "de", "Türliste und Kollisionsprüfung", "data"),
    ("data", "es", "tabla de puertas y detección de colisiones", "data"),
    ("data", "fr", "nomenclature des portes et détection de conflits", "data"),
    ("data", "ar", "جدول الأبواب وفحص التصادم", "data"),
    ("data", "ja", "ドア集計表と干渉チェック", "data"),
    ("data", "zh", "门明细表和碰撞检查", "data"),
    ("data", "ru", "\u{432}\u{435}\u{434}\u{43e}\u{43c}\u{43e}\u{441}\u{442}\u{44c} \u{434}\u{432}\u{435}\u{440}\u{435}\u{439} \u{438} \u{43f}\u{440}\u{43e}\u{432}\u{435}\u{440}\u{43a}\u{430} \u{43a}\u{43e}\u{43b}\u{43b}\u{438}\u{437}\u{438}\u{439}", "data"),
    ("data", "pt", "tabela de portas e verificação de colisões", "data"),
    ("data", "hi", "दरवाज़ों की अनुसूची और टकराव जांच", "data"),
    ("view", "en", "isolate the walls and colour by type", "view"),
    ("view", "de", "Wände isolieren und nach Typ einfärben", "view"),
    ("view", "es", "aísla los muros y colorea por tipo", "view"),
    ("view", "fr", "isole les murs et colorie par type", "view"),
    ("view", "ar", "اعزل الجدران ولوّن حسب النوع", "view"),
    ("view", "ja", "壁を分離して種類別に色分け", "view"),
    ("view", "zh", "隔离墙并按类型着色", "view"),
    ("view", "ru", "\u{438}\u{437}\u{43e}\u{43b}\u{438}\u{440}\u{443}\u{439} \u{441}\u{442}\u{435}\u{43d}\u{44b} \u{438} \u{440}\u{430}\u{441}\u{43a}\u{440}\u{430}\u{441}\u{44c} \u{43f}\u{43e} \u{442}\u{438}\u{43f}\u{443}", "view"),
    ("view", "pt", "isole as paredes e colora por tipo", "view"),
    ("view", "hi", "दीवारों को अलग करें और प्रकार के अनुसार रंग दें", "view"),
    ("types", "en", "change the wall type", "types"),
    ("types", "de", "Wandtyp ändern", "types"),
    ("types", "es", "cambia el tipo de muro", "types"),
    ("types", "fr", "change le type de mur", "types"),
    ("types", "ar", "غيّر نوع الجدار", "types"),
    ("types", "ja", "壁タイプを変更", "types"),
    ("types", "zh", "更改墙类型", "types"),
    ("types", "ru", "\u{441}\u{43c}\u{435}\u{43d}\u{438} \u{442}\u{438}\u{43f} \u{441}\u{442}\u{435}\u{43d}\u{44b}", "types"),
    ("types", "pt", "altere o tipo de parede", "types"),
    ("types", "hi", "दीवार का प्रकार बदलें", "types"),
    ("pointcloud", "en", "place the point cloud", "pointcloud"),
    ("pointcloud", "de", "Punktwolke platzieren", "pointcloud"),
    ("pointcloud", "es", "coloca la nube de puntos", "pointcloud"),
    ("pointcloud", "fr", "place le nuage de points", "pointcloud"),
    ("pointcloud", "ar", "ضع سحابة النقاط", "pointcloud"),
    ("pointcloud", "ja", "点群を配置", "pointcloud"),
    ("pointcloud", "zh", "放置点云", "pointcloud"),
    ("pointcloud", "ru", "\u{440}\u{430}\u{437}\u{43c}\u{435}\u{441}\u{442}\u{438} \u{43e}\u{431}\u{43b}\u{430}\u{43a}\u{43e} \u{442}\u{43e}\u{447}\u{435}\u{43a}", "pointcloud"),
    ("pointcloud", "pt", "posicione a nuvem de pontos", "pointcloud"),
    ("pointcloud", "hi", "पॉइंट क्लाउड रखें", "pointcloud"),
    ("steel", "en", "bolted steel truss connection", "steel"),
    ("steel", "de", "Stahlfachwerk Schraubverbindung", "steel"),
    ("steel", "es", "cercha de acero con conexión atornillada", "steel"),
    ("steel", "fr", "treillis en acier assemblage boulonné", "steel"),
    ("steel", "ar", "جملون فولاذي بوصلة مسمارية", "steel"),
    ("steel", "ja", "鉄骨トラスのボルト接合", "steel"),
    ("steel", "zh", "钢桁架螺栓连接", "steel"),
    ("steel", "ru", "\u{441}\u{442}\u{430}\u{43b}\u{44c}\u{43d}\u{430}\u{44f} \u{444}\u{435}\u{440}\u{43c}\u{430} \u{431}\u{43e}\u{43b}\u{442}\u{43e}\u{432}\u{43e}\u{435} \u{441}\u{43e}\u{435}\u{434}\u{438}\u{43d}\u{435}\u{43d}\u{438}\u{435}", "steel"),
    ("steel", "pt", "treliça de aço com ligação parafusada", "steel"),
    ("steel", "hi", "स्टील ट्रस बोल्ट कनेक्शन", "steel"),
    ("mep", "en", "furnish the office with a sofa and a desk", "furniture"),
    ("mep", "de", "möbliere das Büro mit Sofa und Schreibtisch", "furniture"),
    ("mep", "es", "amuebla la oficina con un sofá y un escritorio", "furniture"),
    ("mep", "fr", "meuble le bureau avec un canapé et une armoire", "furniture"),
    ("mep", "ar", "فرّش المكتب بأريكة وخزانة", "furniture"),
    ("mep", "ja", "オフィスに家具とソファを配置", "furniture"),
    ("mep", "zh", "给办公室布置家具和沙发", "furniture"),
    ("mep", "ru", "\u{43e}\u{431}\u{441}\u{442}\u{430}\u{432}\u{44c} \u{43e}\u{444}\u{438}\u{441} \u{43c}\u{435}\u{431}\u{435}\u{43b}\u{44c}\u{44e} \u{438} \u{434}\u{438}\u{432}\u{430}\u{43d}\u{43e}\u{43c}", "furniture"),
    ("mep", "pt", "mobilie o escritório com sofá e guarda-roupa", "furniture"),
    ("mep", "hi", "कार्यालय में फर्नीचर और सोफा रखें", "furniture"),
];

#[test]
fn every_subject_loads_its_group_in_every_language() {
    let mut lost = vec![];
    let mut langs = std::collections::BTreeSet::new();
    for (group, lang, text, topic) in REQUESTS {
        langs.insert(*lang);
        let got = intent_groups(text);
        if !got.contains(group) {
            lost.push(format!("{lang} {topic}: no {group} in {got:?}: {text}"));
        }
    }
    assert_eq!(langs.len(), 10, "{langs:?}");
    assert!(lost.is_empty(), "requests that miss their group:\n{}", lost.join("\n"));
}

#[test]
fn spelling_and_encoding_do_not_hide_a_subject() {
    let same = |plain: &str, other: &str, group: &str| {
        assert!(intent_groups(plain).contains(group), "{plain}");
        assert!(intent_groups(other).contains(group), "{other:?}");
    };
    // accents typed as a base letter and a combining mark
    same("L\u{fc}ftungskanal verlegen", "Lu\u{308}ftungskanal verlegen", "mep");
    same("Am\u{e9}nage une gaine", "Ame\u{301}nage une gaine", "mep");
    same("colisi\u{f3}n entre vigas", "colisiones entre vigas", "data");
    // Arabic vowel marks, hamza forms and bidi marks around the word
    same("\u{62d}\u{631}\u{643} \u{627}\u{644}\u{62c}\u{62f}\u{627}\u{631}", "\u{62d}\u{631}\u{651}\u{643} \u{627}\u{644}\u{62c}\u{62f}\u{627}\u{631}", "modify");
    same("\u{627}\u{646}\u{633}\u{62e} \u{627}\u{644}\u{62c}\u{62f}\u{627}\u{631}", "\u{200f}\u{623}\u{646}\u{633}\u{62e} \u{627}\u{644}\u{62c}\u{62f}\u{627}\u{631}", "modify");
    // the Arabic article before the subject
    same("\u{62a}\u{647}\u{648}\u{64a}\u{629} \u{627}\u{644}\u{645}\u{628}\u{646}\u{649}", "\u{627}\u{644}\u{62a}\u{647}\u{648}\u{64a}\u{629} \u{627}\u{644}\u{645}\u{628}\u{646}\u{649}", "mep");
    same("\u{623}\u{62b}\u{627}\u{62b}", "\u{627}\u{644}\u{623}\u{62b}\u{627}\u{62b}", "mep");
    same("\u{623}\u{646}\u{627}\u{628}\u{64a}\u{628}", "\u{627}\u{644}\u{623}\u{646}\u{627}\u{628}\u{64a}\u{628}", "mep");
    // full-width Latin, as Japanese and Chinese keyboards produce it
    same("ifc", "\u{ff29}\u{ff26}\u{ff23}", "drawings");
    // a Devanagari nukta typed as its own mark
    same("\u{92b}\u{930}\u{94d}\u{928}\u{940}\u{91a}\u{930} \u{930}\u{916}\u{947}\u{902}", "\u{92b}\u{93c}\u{930}\u{94d}\u{928}\u{940}\u{91a}\u{930} \u{930}\u{916}\u{947}\u{902}", "mep");
    // upper case of every script
    same("clash check", "CLASH CHECK", "data");
    same("\u{41f}\u{420}\u{41e}\u{412}\u{415}\u{420}\u{44c} \u{41a}\u{41e}\u{41b}\u{41b}\u{418}\u{417}\u{418}\u{418}", "\u{43f}\u{440}\u{43e}\u{432}\u{435}\u{440}\u{44c} \u{43a}\u{43e}\u{43b}\u{43b}\u{438}\u{437}\u{438}\u{438}", "data");
}

#[test]
fn a_word_that_continues_a_longer_word_is_not_a_subject() {
    // Indic vowel signs and Latin letters before the match make it the middle of a word
    assert!(!intent_groups("xpipe and xduct").contains("mep"));
    assert!(!intent_groups("\u{905}\u{92a}\u{93e}\u{907}\u{92a}").contains("mep"));
    assert!(!intent_groups("\u{915}\u{93e}\u{92a}\u{93e}\u{907}\u{92a}").contains("mep"));
    assert!(intent_groups("route the pipe").contains("mep"));
}

/// A word with another sense in the request is not the subject: a family house is no component
/// family, a gable roof no truss, a corner no colour.
#[test]
fn a_word_in_another_sense_loads_nothing() {
    let mut bad = vec![];
    for (text, not) in [
        ("a family house with a garage", "scripts"),
        ("Einfamilienhaus mit Garage", "scripts"),
        ("una casa familiar", "scripts"),
        ("une maison familiale", "scripts"),
        ("\u{645}\u{646}\u{632}\u{644} \u{628}\u{633}\u{642}\u{641} \u{62c}\u{645}\u{644}\u{648}\u{646}\u{64a}", "steel"),
        ("the corridor and the corner of the core", "view"),
        ("the normal height of a room", "norms_lookup"),
        ("a range of heights", "view"),
    ] {
        if intent_groups(text).contains(not) {
            bad.push(format!("{text}: {not}"));
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
    for (text, want) in [("a window family with two sizes", "scripts"), ("pinte de cor azul", "view"), ("the norms for stairs", "norms_lookup")] {
        assert!(intent_groups(text).contains(want), "{text}");
    }
}

/// "Move" loads what moves things, not levels, types and tracing with it.
#[test]
fn an_edit_loads_the_group_of_its_verb_alone() {
    for (text, want) in [
        ("move the wall", vec!["modify"]),
        ("verschiebe die Wand", vec!["modify"]),
        ("\u{79fb}\u{52a8}\u{5899}", vec!["modify"]),
        ("add a new level at 3 m", vec!["shape"]),
        ("change the wall type", vec!["types"]),
        ("edit the terrain", vec!["create_terrain", "edit_terrain"]),
    ] {
        assert_eq!(intent_groups(text).into_iter().collect::<Vec<_>>(), want, "{text}");
    }
}

#[test]
fn a_label_is_found_as_a_phrase_or_by_its_longer_words() {
    let got = |text: &str, label: &'static str| {
        ddc_ai::toolset::preselect(text, &|k| if k == "cmd.arch.railing" { vec![label.to_string()] } else { vec![] }, &[]).contains("add_railing")
    };
    assert!(got("a railing at the stair", "Railing") && got("two RAILINGS", "Railing"));
    assert!(got("\u{6dfb}\u{52a0}\u{680f}\u{6746}", "\u{680f}\u{6746}"));
    assert!(got("glass for the balcony balustrade", "Balcony balustrade"));
    assert!(!got("a balcony", "Balcony balustrade") && !got("trail", "Railing") && !got("", "Railing") && !got("rail", ""));
}

#[test]
fn folding_is_stable() {
    for t in ["L\u{fc}ftung", "\u{623}\u{646}\u{633}\u{62e}", "\u{ff28}\u{ff29}", "\u{41a}\u{41e}\u{41b}"] {
        let once = fold_text(t);
        assert_eq!(fold_text(&once), once, "{t}");
    }
    assert_eq!(fold_text("Stra\u{df}e"), "strasse");
    assert_eq!(fold_text("\u{130}stanbul"), "istanbul");
}
