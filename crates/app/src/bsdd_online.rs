// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The public bSDD text search as the online source of `ddc_model::bsdd`. Used only when the
//! person turned the setting on; the request holds the search text and the dictionary, never
//! model data.


#[cfg(not(target_arch = "wasm32"))]
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);
#[cfg(not(target_arch = "wasm32"))]
const MAX_BODY: u64 = 1024 * 1024;

pub struct Bsdd;

#[cfg(not(target_arch = "wasm32"))]
impl ddc_model::bsdd::Online for Bsdd {
    fn search(&self, text: &str, dictionary: Option<&str>) -> Result<Vec<ddc_model::bsdd::Class>, String> {
        use std::io::Read;
        use std::sync::Arc;
        let url = ddc_model::bsdd::search_url(text, dictionary);
        let tls = native_tls::TlsConnector::new().map_err(|e| format!("tls: {e}"))?;
        let agent = ureq::AgentBuilder::new()
            .tls_connector(Arc::new(tls))
            .redirects(0)
            .timeout(TIMEOUT)
            .timeout_connect(TIMEOUT)
            .https_only(true)
            .user_agent("OpenConstructionDesign")
            .build();
        let r = agent.get(&url).set("Accept", "application/json").call().map_err(|e| match e {
            ureq::Error::Status(c, _) => format!("HTTP {c}"),
            e => e.to_string(),
        })?;
        let mut body = String::new();
        r.into_reader().take(MAX_BODY + 1).read_to_string(&mut body).map_err(|e| e.to_string())?;
        if body.len() as u64 > MAX_BODY {
            return Err("answer too large".into());
        }
        ddc_model::bsdd::parse_online(&body)
    }
}

#[cfg(target_arch = "wasm32")]
impl ddc_model::bsdd::Online for Bsdd {
    fn search(&self, _: &str, _: Option<&str>) -> Result<Vec<ddc_model::bsdd::Class>, String> {
        Err("no online lookup in the browser".into())
    }
}

/// Installs the source; the setting decides whether it is ever asked.
pub fn install() {
    ddc_model::bsdd::set_provider(Box::new(Bsdd));
}
