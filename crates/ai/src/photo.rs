// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! AI photo: the request that turns aligned control passes into a photoreal marketing image.
//! `plan` is the dry-run: it builds exactly what `send` would put on the wire and shows it
//! without images or key. `send` is the only network call; it needs the user's own key and a
//! consent for the host, and is never reached from `plan`.

use crate::egress::consent_key;
#[cfg(all(feature = "photo", not(target_arch = "wasm32")))]
use crate::egress::EgressGuard;
#[cfg(all(feature = "photo", not(target_arch = "wasm32")))]
use crate::secret::Secret;
use base64::Engine;
use serde_json::{json, Value};

/// The model gateway of the AI settings; its chat endpoint takes several images and returns one.
pub fn endpoint() -> String {
    format!("{}/chat/completions", crate::gateway::GATEWAY_URL)
}
/// Rough price of one result image in USD; the provider's bill is the truth.
pub const EST_USD_PER_IMAGE: f64 = 0.04;

/// What each input image is, in the order the prompt names them.
pub const ROLES: [&str; 5] = ["beauty", "depth", "normal", "mask", "edges"];

#[derive(Clone, Debug)]
pub struct Input {
    pub role: &'static str,
    pub png: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct PhotoRequest {
    pub model: String,
    /// Extra wishes of the user (daylight, season, materials); appended to the fixed rules.
    pub style: String,
    pub inputs: Vec<Input>,
}

/// What would be sent: shown to the user before anything leaves the machine.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub url: String,
    pub host: String,
    pub model: String,
    pub images: Vec<(String, usize)>,
    pub total_bytes: usize,
    pub est_usd: f64,
    /// The request body with every image replaced by its role and size.
    pub body_preview: String,
}

impl Plan {
    pub fn text(&self) -> String {
        let imgs: Vec<String> = self.images.iter().map(|(r, n)| format!("{r} {n} B")).collect();
        format!(
            "AI photo: nothing sent yet\nhost: {}\nmodel: {}\nimages: {} ({} B)\nestimated cost: about ${:.2} (estimate, the provider bills)\nresult is labelled \"AI-enhanced, details may be invented\"; marketing only, not for drawings\n{}",
            self.host,
            self.model,
            imgs.join(", "),
            self.total_bytes,
            self.est_usd,
            self.body_preview
        )
    }
}

fn prompt(req: &PhotoRequest) -> String {
    let order: Vec<String> =
        req.inputs.iter().enumerate().map(|(i, x)| format!("image {} is the {}", i + 1, x.role)).collect();
    let mut p = format!(
        "Make one photorealistic architectural photograph from this building view. {}. \
Keep the geometry, camera, proportions, openings and the position of every element exactly as in the \
images: the depth image (white is near), the normal image, the category mask (one colour per element \
category) and the edge image are binding. Do not add, remove or move walls, doors, windows, roofs or \
floors. You may invent surface materials, light, sky, planting and people, but not structure.",
        order.join(", ")
    );
    if req.inputs.iter().any(|x| x.role == "beauty") {
        p.push_str(" Keep the overall brightness and exposure of the beauty image.");
    }
    let style = req.style.trim();
    if !style.is_empty() {
        p.push_str(" Style wishes: ");
        p.push_str(style);
    }
    p
}

fn body(req: &PhotoRequest, with_images: bool) -> Value {
    let mut content = vec![json!({"type": "text", "text": prompt(req)})];
    for x in &req.inputs {
        let url = if with_images {
            format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&x.png))
        } else {
            format!("<{} png, {} bytes>", x.role, x.png.len())
        };
        content.push(json!({"type": "image_url", "image_url": {"url": url}}));
    }
    json!({
        "model": req.model,
        "modalities": ["image", "text"],
        "messages": [{"role": "user", "content": content}],
    })
}

fn check(req: &PhotoRequest) -> Result<(), String> {
    if req.inputs.is_empty() {
        return Err("no images to send".into());
    }
    if req.model.trim().is_empty() {
        return Err("no model".into());
    }
    for x in &req.inputs {
        if !x.png.starts_with(&[0x89, b'P', b'N', b'G']) {
            return Err(format!("{}: not a PNG", x.role));
        }
    }
    Ok(())
}

/// The dry-run: no key is read, nothing is sent.
pub fn plan(req: &PhotoRequest) -> Result<Plan, String> {
    check(req)?;
    let host = consent_key(&endpoint()).map_err(|e| e.to_string())?;
    Ok(Plan {
        url: endpoint(),
        host,
        model: req.model.clone(),
        images: req.inputs.iter().map(|x| (x.role.to_string(), x.png.len())).collect(),
        total_bytes: req.inputs.iter().map(|x| x.png.len()).sum(),
        est_usd: EST_USD_PER_IMAGE,
        body_preview: serde_json::to_string_pretty(&body(req, false)).unwrap_or_default(),
    })
}

/// The first image of a provider answer as PNG bytes.
pub fn image_of(answer: &Value) -> Result<Vec<u8>, String> {
    let url = answer["choices"][0]["message"]["images"][0]["image_url"]["url"]
        .as_str()
        .ok_or("the answer holds no image")?;
    let b64 = url.strip_prefix("data:").and_then(|r| r.split_once(";base64,")).map(|x| x.1).ok_or("the image is not a data URL")?;
    base64::engine::general_purpose::STANDARD.decode(b64).map_err(|e| format!("image data: {e}"))
}

/// The one network call (feature `photo`). `consented_host` is the host the person agreed to (`Plan::host`);
/// without it, or with a different host, nothing leaves.
#[cfg(all(feature = "photo", not(target_arch = "wasm32")))]
pub fn send(req: &PhotoRequest, key: &Secret, consented_host: Option<&str>) -> Result<Vec<u8>, String> {
    check(req)?;
    let guard = EgressGuard { local_only: false, consented_host: consented_host.map(str::to_string) };
    guard.check_send(&endpoint(), true).map_err(|e| e.to_string())?;
    let agent = crate::http::build_agent(false, true).map_err(|e| e.to_string())?;
    let text = agent
        .post(&endpoint())
        .set("Authorization", &format!("Bearer {}", key.expose()))
        .set("Content-Type", "application/json")
        .timeout(std::time::Duration::from_secs(180))
        .send_string(&body(req, true).to_string())
        .map_err(|e| crate::secret::scrub_known(&e.to_string()))?
        .into_string()
        .map_err(|e| e.to_string())?;
    let answer: Value = serde_json::from_str(&text).map_err(|e| format!("answer: {e}"))?;
    image_of(&answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req() -> PhotoRequest {
        let png = |n: usize| {
            let mut v = vec![0x89, b'P', b'N', b'G'];
            v.resize(n, 7);
            v
        };
        PhotoRequest {
            model: "vendor/image-model".into(),
            style: "golden hour".into(),
            inputs: ROLES.iter().enumerate().map(|(i, r)| Input { role: r, png: png(100 + i) }).collect(),
        }
    }

    #[test]
    fn dry_run_shows_host_cost_and_no_pixels() {
        let p = plan(&req()).unwrap();
        assert_eq!(p.images.len(), 5);
        assert_eq!(p.total_bytes, 100 + 101 + 102 + 103 + 104);
        assert!(p.host.starts_with("https://"));
        let t = p.text();
        for w in ["nothing sent yet", "estimated cost", "AI-enhanced, details may be invented", "golden hour", "<depth png, 101 bytes>"] {
            assert!(t.contains(w), "{w}: {t}");
        }
        assert!(!t.contains("base64,"), "no image data in the preview");
    }

    #[test]
    fn prompt_names_every_image_in_order() {
        let p = prompt(&req());
        let at: Vec<usize> = ROLES.iter().map(|r| p.find(&format!("is the {r}")).unwrap()).collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]));
        assert!(p.contains("Do not add, remove or move"));
        assert!(p.contains("exposure of the beauty image"));
        let mut r = req();
        r.inputs.retain(|x| x.role != "beauty");
        assert!(!prompt(&r).contains("beauty"), "no word of an image that is not sent");
    }

    #[test]
    fn bad_requests_are_refused_before_anything() {
        let mut r = req();
        r.inputs[0].png = b"jpeg".to_vec();
        assert!(plan(&r).is_err());
        r = req();
        r.inputs.clear();
        assert!(plan(&r).is_err());
        r = req();
        r.model = " ".into();
        assert!(plan(&r).is_err());
    }

    #[cfg(feature = "photo")]
    #[test]
    fn send_without_consent_never_connects_and_never_leaks_the_key() {
        let key = Secret::new("FAKEKEY0123456789abcdef");
        for consent in [None, Some("example.org")] {
            let e = send(&req(), &key, consent).unwrap_err();
            assert!(e.contains("no consent"), "{e}");
            assert!(!e.contains("FAKEKEY"), "{e}");
        }
    }

    #[test]
    fn image_of_reads_a_data_url() {
        let ok = json!({"choices": [{"message": {"images": [{"image_url": {"url": "data:image/png;base64,iVBORw=="}}]}}]});
        assert_eq!(image_of(&ok).unwrap(), vec![0x89, b'P', b'N', b'G']);
        assert!(image_of(&json!({"choices": []})).is_err());
        let web = json!({"choices": [{"message": {"images": [{"image_url": {"url": "https://x/y.png"}}]}}]});
        assert!(image_of(&web).is_err());
    }
}
