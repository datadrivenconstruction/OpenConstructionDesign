// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Typed refusals of materials, view templates and view filters: each names the field the user
//! has to change, so the UI can localize it without showing internal text or ids.

use crate::material_values::MatKey;

/// Why a material, template or filter edit was refused (always bad input).
#[derive(Debug, Clone, PartialEq)]
pub enum FieldErr {
    MaterialName,
    MaterialColor,
    MaterialHatch(String),
    MaterialValue,
    /// A value that no solid has, in its shown unit: mostly a wrong unit.
    MaterialRange {
        key: MatKey,
        value: f64,
    },
    /// Yield stress not below the stiffness.
    MaterialYield,
    TemplateName,
    FilterName,
    FilterCategory(String),
    FilterRuleParam,
    /// Family values that turn a form inside out; its extent in mm before and after.
    InsideOut {
        form: String,
        from: f64,
        to: f64,
    },
    /// A value set now breaks a `rule` of the family.
    RuleBroken {
        family: String,
        rule: String,
    },
    /// Family values with which the voids take all of the bodies.
    NothingLeft {
        family: String,
    },
    /// "Change host" to one the family is not made for; `takes`: the hosting word of the family.
    HostKind {
        family: String,
        takes: &'static str,
    },
    /// The element stands on that host already.
    HostSame,
    /// The host has no place an element could stand on.
    HostPlace,
    /// A group member would leave the host it has in its group.
    HostGroup,
    /// A niche or hole of a wall outline cannot be cut into a curved wall.
    CurvedNiche,
    /// A refused form, join or element by face: its message key, the engine's words and, for a
    /// size too large, the largest that fits.
    Form {
        key: &'static str,
        en: String,
        max: f64,
    },
}

impl FieldErr {
    /// Catalog key of the user message (`view_gfx.err.*`).
    pub fn key(&self) -> &'static str {
        match self {
            FieldErr::MaterialName => "view_gfx.err.material_name",
            FieldErr::MaterialColor => "view_gfx.err.material_color",
            FieldErr::MaterialHatch(_) => "view_gfx.err.material_hatch",
            FieldErr::MaterialValue => "view_gfx.err.material_value",
            FieldErr::MaterialRange { .. } => "materials.err.range",
            FieldErr::MaterialYield => "materials.err.yield",
            FieldErr::TemplateName => "view_gfx.err.template_name",
            FieldErr::FilterName => "view_gfx.err.filter_name",
            FieldErr::FilterCategory(_) => "view_gfx.err.filter_category",
            FieldErr::FilterRuleParam => "view_gfx.err.filter_rule",
            FieldErr::InsideOut { .. } => "ux_library.err_inside_out",
            FieldErr::NothingLeft { .. } => "ux_library.err_nothing_left",
            FieldErr::RuleBroken { .. } => "ux_library.err_rule",
            FieldErr::HostKind { .. } => "fe.host.no_kind",
            FieldErr::HostSame => "fe.host.no_same",
            FieldErr::HostPlace => "fe.host.no_place",
            FieldErr::HostGroup => "fe.host.no_group",
            FieldErr::CurvedNiche => "wprof.err.curved",
            FieldErr::Form { key, .. } => *key,
        }
    }

    /// Message arguments by placeholder name.
    pub fn args(&self) -> Vec<(&'static str, String)> {
        match self {
            FieldErr::MaterialHatch(h) => vec![("hatch", h.clone())],
            FieldErr::FilterCategory(c) => vec![("category", c.clone())],
            FieldErr::MaterialRange { key, value } => {
                let (lo, hi) = key.range();
                vec![("value", value.to_string()), ("lo", lo.to_string()), ("hi", hi.to_string())]
            }
            FieldErr::InsideOut { form, from, to } => {
                vec![("form", form.clone()), ("from", from.to_string()), ("to", to.to_string())]
            }
            FieldErr::NothingLeft { family } => vec![("form", family.clone())],
            FieldErr::RuleBroken { family, rule } => vec![("form", family.clone()), ("rule", rule.clone())],
            FieldErr::HostKind { family, takes } => vec![("family", family.clone()), ("takes", (*takes).into())],
            FieldErr::Form { max, .. } => vec![("max", format!("{max:.3}"))],
            _ => vec![],
        }
    }
}

impl std::fmt::Display for FieldErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FieldErr::MaterialName => f.write_str("material name must be 1..120 characters"),
            FieldErr::MaterialColor => f.write_str("material color is out of range"),
            FieldErr::MaterialHatch(h) => write!(f, "unknown hatch '{h}'"),
            FieldErr::MaterialValue => f.write_str("material property must be a number >= 0"),
            FieldErr::MaterialRange { key, value } => {
                let (lo, hi) = key.range();
                let (w, u) = (key.word(), format!(" {}", key.unit()));
                let u = u.trim_end();
                write!(f, "{w} {value}{u} is not plausible, possible are {lo} to {hi}{u}: check the unit")
            }
            FieldErr::MaterialYield => f.write_str("the yield stress must be smaller than the stiffness E"),
            FieldErr::TemplateName => f.write_str("template name is empty"),
            FieldErr::FilterName => f.write_str("filter name must be 1..120 characters"),
            FieldErr::FilterCategory(c) => write!(f, "unknown category '{c}'"),
            FieldErr::FilterRuleParam => f.write_str("filter rule without a parameter"),
            FieldErr::RuleBroken { family, rule } => write!(
                f,
                "invalid: component: {family}: these values break the rule \"{rule}\"; nothing was changed. Give values the rule holds for"
            ),
            FieldErr::NothingLeft { family } => write!(
                f,
                "invalid: component: {family}: with these values the voids leave nothing of the bodies; nothing was changed. Make the voids smaller or move them"
            ),
            FieldErr::HostKind { family, takes } => {
                let on = match *takes {
                    "wall" => "only a wall",
                    "floor" => "a floor, a roof or none",
                    "ceiling" => "a ceiling or none",
                    _ => "a roof or none",
                };
                write!(f, "{family} does not go on this host; it takes {on}. Nothing was changed")
            }
            FieldErr::Form { en, .. } => f.write_str(en),
            FieldErr::HostSame => f.write_str("it stands on this host already; move_elements moves it there"),
            FieldErr::HostPlace => f.write_str("this host has no place for it; nothing was changed"),
            FieldErr::HostGroup => f.write_str("group members cannot go to a host outside the group: ungroup first"),
            FieldErr::CurvedNiche => {
                f.write_str("a niche cannot be cut into a curved wall yet: remove the niche or keep the wall straight")
            }
            FieldErr::InsideOut { form, from, to } => write!(
                f,
                "invalid: component: {form}: these values turn it inside out (it goes from {from} mm to {to} mm); nothing was changed. Keep the values named so that this extent stays on the side of zero it was"
            ),
        }
    }
}

impl From<FieldErr> for crate::Error {
    fn from(e: FieldErr) -> Self {
        crate::Error::Field(e)
    }
}
