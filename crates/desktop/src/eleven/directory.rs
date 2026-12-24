//! A read-only, explicitly requested view of the saved voices and TTS
//! models. Never switch voices, send dialogue or persist the returned lists.
use super::*;
use crate::provider::Providers;
use serde::de::DeserializeOwned;
use std::{collections::HashSet, time::Duration};
use tokio::sync::oneshot;

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: String,
    label: String,
}
impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.label.is_empty() || self.label == self.id {
            write!(f, "{}", self.id)
        } else {
            write!(f, "{} · {}", self.label, self.id)
        }
    }
}
impl Choice {
    fn new(id: String, name: Option<String>) -> Option<Self> {
        if !identifier(&id) {
            return None;
        }
        let label = name
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(100)
            .collect();
        Some(Self { id, label })
    }
}
#[derive(Default)]
pub struct Directory {
    pub voices: Vec<Choice>,
    pub models: Vec<Choice>,
    pub note: String,
}
pub struct Lookup {
    task: tokio::task::JoinHandle<()>,
    rx: oneshot::Receiver<Directory>,
}
impl Drop for Lookup {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Lookup {
    pub fn start(p: &Providers, key: Secret, #[cfg(test)] fixture: Option<&str>) -> Result<Self> {
        #[cfg(not(test))]
        let host = "https://api.elevenlabs.io";
        #[cfg(test)]
        let host = fixture
            .filter(|s| s.starts_with("http://127.0.0.1:"))
            .ok_or(Error::Invalid("Voice list tests require a local fixture"))?;
        let host = host.to_owned();
        let client = p.client.clone();
        let key = auth(&key).map_err(Error::Invalid)?;
        let (tx, rx) = oneshot::channel();
        let task = p.runtime.spawn(async move {
            let get = |path: &str| {
                client
                    .get(format!("{host}{path}"))
                    .header("xi-api-key", key.clone())
                    .timeout(Duration::from_secs(12))
            };
            let (voices, models) =
                tokio::join!(voices(&client, &host, &key), models(get("/v1/models")));
            let mut result = Directory::default();
            let mut notes = vec![];
            match voices {
                Ok(v) if v.is_empty() => {
                    notes.push("No saved voices. Enter a voice ID directly.".into())
                }
                Ok(v) => result.voices = v,
                Err(e) => notes.push(format!("Voices · {e}")),
            }
            match models {
                Ok(v) if v.is_empty() => notes.push("No speech models listed.".into()),
                Ok(v) => result.models = v,
                Err(e) => notes.push(format!("Models · {e}")),
            }
            result.note = notes.join("  ");
            let _ = tx.send(result);
        });
        Ok(Self { task, rx })
    }
    pub fn poll(&mut self) -> Option<Directory> {
        match self.rx.try_recv() {
            Ok(value) => Some(value),
            Err(oneshot::error::TryRecvError::Empty) => None,
            Err(_) => Some(Directory {
                note: "Listing interrupted".into(),
                ..Default::default()
            }),
        }
    }
}

async fn fetch<T: DeserializeOwned>(req: reqwest::RequestBuilder) -> Parse<T> {
    let mut r = req.send().await.map_err(|_| "Connection failed")?;
    match r.status().as_u16() {
        200 => (),
        401 | 403 => return Err("Key lacks access or is invalid"),
        429 => return Err("Rate limit reached"),
        _ => return Err("Request rejected"),
    }
    let mut data = Vec::new();
    while let Some(packet) = r.chunk().await.map_err(|_| "Response interrupted")? {
        if data.len() + packet.len() > 4 * 1024 * 1024 {
            return Err("Response too large");
        }
        data.extend_from_slice(&packet);
    }
    serde_json::from_slice(&data).map_err(|_| "Invalid response")
}
async fn voices(
    client: &reqwest::Client,
    host: &str,
    key: &reqwest::header::HeaderValue,
) -> Parse<Vec<Choice>> {
    #[derive(Deserialize)]
    struct Voice {
        voice_id: String,
        name: Option<String>,
    }
    #[derive(Deserialize)]
    struct Page {
        voices: Vec<Voice>,
        #[serde(default)]
        has_more: bool,
        next_page_token: Option<String>,
    }
    let mut out = vec![];
    let mut visited = HashSet::new();
    let mut ids = HashSet::new();
    let mut next: Option<String> = None;
    for _ in 0..16 {
        let mut url =
            reqwest::Url::parse(&format!("{host}/v2/voices")).map_err(|_| "Bad endpoint")?;
        url.query_pairs_mut().extend_pairs([
            ("voice_type", "saved"),
            ("page_size", "100"),
            ("include_total_count", "false"),
        ]);
        if let Some(token) = next {
            url.query_pairs_mut().append_pair("next_page_token", &token);
        }
        let page: Page = fetch(
            client
                .get(url)
                .header("xi-api-key", key.clone())
                .timeout(Duration::from_secs(12)),
        )
        .await?;
        for voice in page.voices {
            if let Some(choice) = Choice::new(voice.voice_id, voice.name)
                && ids.insert(choice.id.clone())
            {
                if out.len() >= 1600 {
                    return Err("Too many voices. Enter the voice ID instead.");
                }
                out.push(choice);
            }
        }
        if !page.has_more {
            out.sort_by_cached_key(|c| c.label.to_lowercase());
            return Ok(out);
        }
        let token = page
            .next_page_token
            .filter(|t| !t.is_empty() && t.len() <= 4096 && visited.insert(t.clone()))
            .ok_or("Invalid voice list pagination")?;
        next = Some(token);
    }
    Err("Too many pages. Enter the voice ID instead.")
}
async fn models(req: reqwest::RequestBuilder) -> Parse<Vec<Choice>> {
    #[derive(Deserialize)]
    struct Model {
        model_id: String,
        name: Option<String>,
        can_do_text_to_speech: Option<bool>,
    }
    let v: Vec<Model> = fetch(req).await?;
    if v.len() > 512 {
        return Err("Too many models. Enter the model ID instead.");
    }
    Ok(v.into_iter()
        .filter(|m| m.can_do_text_to_speech != Some(false))
        .filter_map(|m| Choice::new(m.model_id, m.name))
        .collect())
}
