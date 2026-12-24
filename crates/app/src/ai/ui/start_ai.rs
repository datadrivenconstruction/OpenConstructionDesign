// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the first-start screen asks of the assistant: is a connection set up, send the typed
//! description as the first request, pick files to attach.
use super::{with, Action};
use crate::shell::EditorApp;

/// A connection with an address and a model is set up.
pub fn ready(app: &mut EditorApp) -> bool {
    with(|st| {
        st.init(app);
        st.active_ready()
    })
}

/// Opens the assistant and sends `text` as the first request. With no connection the request
/// waits in the chat under the connect card (`ask`), so nothing typed is lost.
pub fn first_request(app: &mut EditorApp, text: &str) {
    super::ask(app, text);
}

/// The last request in the chat, as typed.
pub fn last_request() -> Option<String> {
    with(|st| {
        st.log.iter().rev().find_map(|e| match e {
            super::Entry::User(t) => Some(t.clone()),
            _ => None,
        })
    })
}

/// A request is held back (no connection yet).
pub fn waiting() -> bool {
    with(|st| st.pending.is_some())
}

/// The file dialog of the chat: plan, picture, IFC.
pub fn attach_files(app: &mut EditorApp) {
    with(|st| {
        st.init(app);
        st.watch_project(app);
        st.set_open(app, true);
        st.run(app, Action::AttachFiles);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::Editor;

    fn app() -> EditorApp {
        EditorApp::new(Editor::new_in_memory().unwrap(), None, "test".into())
    }

    #[test]
    fn a_first_request_without_a_connection_waits_in_the_chat() {
        let mut a = app();
        with(|st| st.profiles.clear());
        let had = ready(&mut a);
        first_request(&mut a, "A house, 10 by 8 m");
        with(|st| {
            assert!(!had || st.active_ready());
            let last = st.log.last();
            assert!(matches!(last, Some(super::super::Entry::User(t)) if t == "A house, 10 by 8 m"), "kept in the chat");
            assert!(st.pending.is_some() || st.active_ready(), "waits for a connection");
        });
    }

    #[test]
    fn a_profile_makes_it_ready() {
        let mut a = app();
        // the first look reads the saved profiles from disk: the one of this test comes after it
        ready(&mut a);
        with(|st| st.profiles = vec![ddc_ai::fake::profile()]);
        assert!(ready(&mut a));
        with(|st| st.profiles.clear());
    }
}
