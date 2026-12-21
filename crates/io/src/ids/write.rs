// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Writing an [`Ids`] as IDS 1.0 XML: what the editor of specifications saves, and what the
//! reader takes back unchanged.

use std::fmt::Write as _;

use super::{Card, Facet, Ids, Restr, Spec, Val};

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c if (c as u32) < 0x20 && c != '\n' && c != '\t' => {}
            c => o.push(c),
        }
    }
    o
}

fn restr(r: &Restr) -> String {
    let numeric = [r.min_inc, r.max_inc, r.min_exc, r.max_exc].iter().any(Option::is_some);
    let mut o = format!("<xs:restriction base=\"{}\">", if numeric { "xs:double" } else { "xs:string" });
    for e in &r.enums {
        let _ = write!(o, "<xs:enumeration value=\"{}\"/>", esc(e));
    }
    for (p, _) in &r.patterns {
        let _ = write!(o, "<xs:pattern value=\"{}\"/>", esc(p));
    }
    for (tag, v) in [("minInclusive", r.min_inc), ("maxInclusive", r.max_inc), ("minExclusive", r.min_exc), ("maxExclusive", r.max_exc)] {
        if let Some(v) = v {
            let _ = write!(o, "<xs:{tag} value=\"{v}\"/>");
        }
    }
    for (tag, v) in [("length", r.length), ("minLength", r.min_len), ("maxLength", r.max_len)] {
        if let Some(v) = v {
            let _ = write!(o, "<xs:{tag} value=\"{v}\"/>");
        }
    }
    o.push_str("</xs:restriction>");
    o
}

fn val(tag: &str, v: &Val) -> String {
    match v {
        Val::Simple(s) => format!("<{tag}><simpleValue>{}</simpleValue></{tag}>", esc(s)),
        Val::Restr(r) => format!("<{tag}>{}</{tag}>", restr(r)),
    }
}

fn opt(tag: &str, v: &Option<Val>) -> String {
    v.as_ref().map(|v| val(tag, v)).unwrap_or_default()
}

fn facet(f: &Facet, card: Option<Card>) -> String {
    let c = match card {
        Some(Card::Optional) => " cardinality=\"optional\"",
        Some(Card::Prohibited) => " cardinality=\"prohibited\"",
        _ => "",
    };
    match f {
        Facet::Entity { name, predefined } => {
            format!("<entity>{}{}</entity>", val("name", name), opt("predefinedType", predefined))
        }
        Facet::Attribute { name, value } => format!("<attribute{c}>{}{}</attribute>", val("name", name), opt("value", value)),
        Facet::Property { set, name, value, data_type } => {
            let dt = data_type.as_ref().map(|t| format!(" dataType=\"{}\"", esc(t))).unwrap_or_default();
            format!(
                "<property{dt}{c}>{}{}{}</property>",
                val("propertySet", set),
                val("baseName", name),
                opt("value", value)
            )
        }
        Facet::Classification { system, value } => {
            format!("<classification{c}>{}{}</classification>", opt("value", value), opt("system", system))
        }
        Facet::Material { value } => format!("<material{c}>{}</material>", opt("value", value)),
        Facet::PartOf { entity, predefined, relation } => {
            let rel = relation.as_ref().map(|r| format!(" relation=\"{}\"", esc(r))).unwrap_or_default();
            format!(
                "<partOf{rel}{c}><entity>{}{}</entity></partOf>",
                val("name", entity),
                opt("predefinedType", predefined)
            )
        }
    }
}

fn spec(s: &Spec) -> String {
    let (min, max) = match s.card {
        Card::Required => ("1", "unbounded"),
        Card::Optional => ("0", "unbounded"),
        Card::Prohibited => ("0", "0"),
    };
    let mut o = format!("<specification name=\"{}\"", esc(&s.name));
    if !s.ifc_version.is_empty() {
        let _ = write!(o, " ifcVersion=\"{}\"", esc(&s.ifc_version));
    }
    if !s.description.is_empty() {
        let _ = write!(o, " description=\"{}\"", esc(&s.description));
    }
    if !s.instructions.is_empty() {
        let _ = write!(o, " instructions=\"{}\"", esc(&s.instructions));
    }
    let _ = write!(o, "><applicability minOccurs=\"{min}\" maxOccurs=\"{max}\">");
    for f in &s.applicability {
        o.push_str(&facet(f, None));
    }
    o.push_str("</applicability>");
    if !s.requirements.is_empty() {
        o.push_str("<requirements>");
        for (f, c) in &s.requirements {
            o.push_str(&facet(f, Some(*c)));
        }
        o.push_str("</requirements>");
    }
    o.push_str("</specification>");
    o
}

/// The IDS as a document that [`super::parse`] reads back to the same specifications.
pub fn to_xml(ids: &Ids) -> String {
    let mut o = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ids xmlns=\"http://standards.buildingsmart.org/IDS\" xmlns:xs=\"http://www.w3.org/2001/XMLSchema\">\n",
    );
    let _ = writeln!(o, "<info><title>{}</title></info>", esc(&ids.title));
    o.push_str("<specifications>\n");
    for s in &ids.specs {
        o.push_str(&spec(s));
        o.push('\n');
    }
    o.push_str("</specifications>\n</ids>\n");
    o
}

#[cfg(test)]
mod tests {
    use super::super::{parse, Card, Facet, Val};
    use super::to_xml;

    #[test]
    fn a_written_ids_reads_back_the_same() {
        let src = r#"<ids xmlns:xs="http://www.w3.org/2001/XMLSchema"><info><title>T &amp; U</title></info><specifications>
<specification name="W" ifcVersion="IFC4" instructions="do &lt;it&gt;"><applicability minOccurs="0" maxOccurs="unbounded"><entity><name><simpleValue>IFCWALL</simpleValue></name><predefinedType><simpleValue>SOLIDWALL</simpleValue></predefinedType></entity></applicability>
<requirements><property dataType="IFCLABEL" cardinality="optional"><propertySet><simpleValue>Pset_WallCommon</simpleValue></propertySet><baseName><simpleValue>FireRating</simpleValue></baseName><value><xs:restriction base="xs:string"><xs:enumeration value="EI30"/><xs:enumeration value="EI60"/></xs:restriction></value></property>
<attribute><name><simpleValue>Name</simpleValue></name><value><xs:restriction base="xs:string"><xs:pattern value="W[0-9]+"/><xs:minLength value="2"/></xs:restriction></value></attribute>
<attribute><name><simpleValue>Tag</simpleValue></name><value><xs:restriction base="xs:double"><xs:minExclusive value="0"/><xs:maxInclusive value="2.5"/></xs:restriction></value></attribute>
<classification cardinality="prohibited"><value><simpleValue>Ef_25</simpleValue></value><system><simpleValue>Uniclass</simpleValue></system></classification>
<material><value><simpleValue>Concrete</simpleValue></value></material>
<partOf relation="IFCRELAGGREGATES"><entity><name><simpleValue>IFCBUILDING</simpleValue></name></entity></partOf></requirements></specification>
<specification name="None"><applicability minOccurs="0" maxOccurs="0"><entity><name><simpleValue>IFCSLAB</simpleValue></name></entity></applicability></specification></specifications></ids>"#;
        let a = parse(src).expect("source reads");
        let xml = to_xml(&a);
        let b = parse(&xml).expect("written text reads");
        assert_eq!(a.title, b.title);
        assert_eq!(a.specs.len(), b.specs.len());
        for (x, y) in a.specs.iter().zip(&b.specs) {
            assert_eq!((&x.name, x.card, &x.instructions, &x.ifc_version), (&y.name, y.card, &y.instructions, &y.ifc_version));
            assert_eq!(format!("{:?}", x.applicability), format!("{:?}", y.applicability));
            assert_eq!(x.requirements.len(), y.requirements.len());
            for ((f, c), (g, d)) in x.requirements.iter().zip(&y.requirements) {
                assert_eq!(c, d);
                assert_eq!(format!("{f:?}"), format!("{g:?}"));
            }
        }
        assert_eq!(b.specs[1].card, Card::Prohibited);
        assert!(matches!(&b.specs[0].requirements[0].0, Facet::Property { value: Some(Val::Restr(r)), .. } if r.enums.len() == 2));
        assert_eq!(to_xml(&b), xml);
    }
}
