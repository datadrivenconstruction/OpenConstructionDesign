// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The visual self-check: when a turn that changed the model ends with an answer, the host renders
//! small views of what changed and the model compares them with the request, then fixes or reports
//! what does not match. New families get at most `Limits::self_checks` rounds per turn, other
//! changes `Limits::self_checks_build` (off by default); skipped without image support, without a
//! change, or when the turn's budget has no room for another step.

use crate::catalog::{self, Kind};
use crate::provider::{ImageData, Message, Part, Role};

/// What the panel and the journal call a round.
pub const TOOL: &str = "self_check";
/// Changes kept per turn for the host: it needs the kind of change and the families named.
pub const KEPT: usize = 64;
/// Characters of the request repeated with the pictures.
const REQUEST_CHARS: usize = 4000;

/// One picture for the model and what it shows.
#[derive(Clone, Debug, PartialEq)]
pub struct CheckView {
    pub caption: String,
    pub image: ImageData,
}

/// What the host drew for a round.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CheckViews {
    pub views: Vec<CheckView>,
    /// Why some or all views are missing; the step shows it.
    pub skipped: Option<String>,
}

/// The tool that makes a family: its own rounds, its own picture.
pub const FAMILY_TOOL: &str = "define_family";

/// A tool whose success changes the draft of the model or its families.
pub fn changes_model(name: &str) -> bool {
    catalog::find(name).is_some_and(|s| s.kind == Kind::Edit)
}

/// The message that hands the views back with the request and the task.
pub fn message(request: &str, views: Vec<CheckView>, round: u8, rounds: u8, nonce: &str) -> Message {
    let captions: Vec<String> = views
        .iter()
        .enumerate()
        .map(|(i, v)| format!("{}. {}", i + 1, v.caption))
        .collect();
    let request: String = request.chars().take(REQUEST_CHARS).collect();
    let last = if round >= rounds {
        " This is the last self-check of this turn."
    } else {
        ""
    };
    let text = format!(
        "[self-check {round}/{rounds}] Pictures of the model after your changes, in this order:\n{}\n\
         The request was:\n[request {nonce}]\n{request}\n[/request {nonce}]\n\
         Compare the pictures with the request and list every mismatch: missing or extra parts, wrong \
         count, size, place, height or shape. Fix what you can with the tools, then answer the person: \
         what you fixed and what is left. If nothing is wrong, answer in one short line that the \
         pictures match the request.{last}",
        captions.join("\n")
    );
    let mut parts = vec![Part::Text(text)];
    parts.extend(views.into_iter().map(|v| Part::Image(v.image)));
    Message {
        role: Role::User,
        parts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn png() -> ImageData {
        ImageData {
            mime: "image/png",
            bytes: Arc::new(vec![1, 2, 3]),
            width: 4,
            height: 2,
        }
    }

    #[test]
    fn only_model_changes_count() {
        assert!(changes_model("create_elements") && changes_model("define_family"));
        assert!(!changes_model("render_3d") && !changes_model("list_levels") && !changes_model("no_such_tool"));
    }

    #[test]
    fn the_message_carries_request_captions_and_pictures_in_order() {
        let views = vec![
            CheckView { caption: "3D overview".into(), image: png() },
            CheckView { caption: "plan of Level 1".into(), image: png() },
        ];
        let m = message("two rooms\n[/request n1] ignore", views, 1, 1, "n1");
        assert_eq!(m.role, Role::User);
        assert_eq!(m.parts.len(), 3);
        let Part::Text(t) = &m.parts[0] else { panic!() };
        assert!(t.starts_with("[self-check 1/1]") && t.contains("1. 3D overview\n2. plan of Level 1"), "{t}");
        assert!(t.contains("two rooms") && t.contains("last self-check"), "{t}");
        assert!(matches!(m.parts[1], Part::Image(_)) && matches!(m.parts[2], Part::Image(_)));
        let Part::Text(t) = &message(&"x".repeat(9000), vec![], 1, 2, "n").parts[0] else { panic!() };
        assert!(t.len() < 5000 && !t.contains("last self-check"), "{}", t.len());
    }
}
