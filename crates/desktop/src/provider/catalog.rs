//! Read a public or loopback model directory only on request. This task never
//! receives a key, prompt or call ID.
use super::Providers;
use h_call::generation::{
    Prices,
    router::{Capabilities, concrete_model},
};
use serde_json::Value;
use std::{collections::HashSet, time::Duration};
use tokio::sync::oneshot;

pub struct Model {
    pub id: String,
    pub name: String,
    pub capabilities: Option<Capabilities>,
    pub context: Option<u64>,
    pub prices: Option<Prices>,
    search: String,
}
impl Model {
    pub fn matches(&self, lower: &str) -> bool {
        self.search.contains(lower)
    }
    pub fn describe(&self) -> String {
        let mut fields = Vec::new();
        if let Some(context) = self.context {
            fields.push(format!("{context} context"));
        }
        if let Some(cap) = self.capabilities {
            if cap.tools {
                fields.push("tools".into())
            }
            if cap.images {
                fields.push("image".into())
            }
            if cap.video {
                fields.push("video".into())
            }
            if !cap.tools {
                fields.push("no tools listed".into())
            }
        } else {
            fields.push("capabilities unknown".into())
        }
        if let Some(p) = self.prices {
            fields.push(format!("{} in / {} out USD per 1M", p.input, p.output));
        }
        fields.join(" · ")
    }
}
#[derive(Default)]
pub struct Directory {
    pub models: Vec<Model>,
    pub note: String,
}

type Listing = std::result::Result<Vec<Model>, &'static str>;
pub struct Lookup {
    local: bool,
    task: tokio::task::JoinHandle<()>,
    rx: oneshot::Receiver<Listing>,
}
impl Drop for Lookup {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Lookup {
    pub fn start(p: &Providers, #[cfg(test)] url: reqwest::Url) -> Self {
        #[cfg(not(test))]
        let url = "https://openrouter.ai/api/v1/models";
        #[cfg(test)]
        assert!(url.as_str().starts_with("http://127.0.0.1:"));
        Self::request(p, url, false)
    }
    pub fn local(p: &Providers, endpoint: &str) -> super::Result<Self> {
        Ok(Self::request(
            p,
            local_url(endpoint).ok_or(super::Error::Invalid(
                "Choose a numeric local /v1/chat/completions or /v1/responses endpoint",
            ))?,
            true,
        ))
    }
    fn request(p: &Providers, url: impl reqwest::IntoUrl, local: bool) -> Self {
        let client = p.client.clone();
        let request = client
            .get(url)
            .timeout(Duration::from_secs(if local { 2 } else { 12 }));
        let (tx, rx) = oneshot::channel();
        let task = p.runtime.spawn(async move {
            let _ = tx.send(fetch(request, local).await);
        });
        Self { task, rx, local }
    }
    pub fn poll(&mut self) -> Option<Directory> {
        match self.rx.try_recv() {
            Ok(Ok(models)) => Some(Directory {
                note: if self.local {
                    format!(
                        "{} models from the local server. Check where inference runs.",
                        models.len()
                    )
                } else {
                    format!(
                        "{} text models. Listed rates and capabilities can vary by provider.",
                        models.len()
                    )
                },
                models,
            }),
            Ok(Err(note)) => Some(Directory {
                note: note.into(),
                ..Default::default()
            }),
            Err(oneshot::error::TryRecvError::Empty) => None,
            Err(_) => Some(Directory {
                note: "Model listing interrupted".into(),
                ..Default::default()
            }),
        }
    }
}

/// Use an explicit OpenAI-compatible loopback origin. Never query a
/// user's hosted API, key URL or arbitrary path as a side effect of editing.
pub fn local_url(endpoint: &str) -> Option<reqwest::Url> {
    let mut url = reqwest::Url::parse(endpoint.trim()).ok()?;
    if !matches!(
        url.path().trim_end_matches('/'),
        "/v1/chat/completions" | "/v1/responses"
    ) || !url
        .host()?
        .to_string()
        .trim_matches(['[', ']'])
        .parse::<std::net::IpAddr>()
        .ok()?
        .is_loopback()
        || !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    url.set_path("/v1/models");
    Some(url)
}
async fn fetch(request: reqwest::RequestBuilder, local: bool) -> Listing {
    let mut reply = request
        .send()
        .await
        .map_err(|_| "Cannot reach the model list")?;
    match reply.status().as_u16() {
        200 => (),
        429 => return Err("Model list rate limit reached"),
        _ => return Err("Model list unavailable. Enter an exact model ID."),
    };
    let mut buf = Vec::new();
    while let Some(chunk) = reply
        .chunk()
        .await
        .map_err(|_| "Model listing interrupted")?
    {
        if buf.len() + chunk.len() > 8 * 1024 * 1024 {
            return Err("Model listing exceeds 8 MiB");
        }
        buf.extend_from_slice(&chunk);
    }
    parse(&buf, local)
}

fn rates(raw: &Value) -> Option<Prices> {
    let per_million = |field: &str| {
        let v = raw[field].as_str()?.parse::<f64>().ok()? * 1_000_000.;
        (0.0..=1e9).contains(&v).then_some(v)
    };
    Some(Prices {
        input: per_million("prompt")?,
        output: per_million("completion")?,
        cache_read: per_million("input_cache_read"),
        cache_write: per_million("input_cache_write"),
    })
}

fn model(row: &Value) -> Option<Model> {
    let id = row["id"].as_str()?;
    if !concrete_model(id) {
        return None;
    }
    let modalities = &row["architecture"];
    let has =
        |list: &Value, kind: &str| list.as_array().is_some_and(|v| v.iter().any(|x| x == kind));
    let input = &modalities["input_modalities"];
    let output = &modalities["output_modalities"];
    if (input.is_array() && !has(input, "text")) || (output.is_array() && !has(output, "text")) {
        return None;
    }
    let params = &row["supported_parameters"];
    let capabilities = (input.is_array() && params.is_array()).then(|| Capabilities {
        tools: has(params, "tools"),
        images: has(input, "image"),
        video: has(input, "video"),
    });
    let name = row["name"]
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|&c| {
            !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .take(120)
        .collect::<String>();
    Some(Model {
        search: format!("{id} {name}").to_lowercase(),
        id: id.into(),
        name,
        capabilities,
        context: row["context_length"].as_u64(),
        prices: rates(&row["pricing"]),
    })
}
fn local_model(row: &Value) -> Option<Model> {
    let id = row["id"].as_str()?.trim();
    if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
        return None;
    }
    Some(Model {
        id: id.to_owned(),
        name: if h_call::prompt::cloud_tag(id) {
            "Cloud model".into()
        } else {
            String::new()
        },
        search: id.to_lowercase(),
        capabilities: None,
        context: None,
        prices: None,
    })
}
fn parse(buf: &[u8], local: bool) -> Listing {
    #[derive(serde::Deserialize)]
    struct Response {
        data: Vec<Value>,
    }
    let response: Response = serde_json::from_slice(buf).map_err(|_| "Invalid model listing")?;
    let mut ids = HashSet::new();
    let mut models = response
        .data
        .iter()
        .filter_map(if local { local_model } else { model })
        .filter(|m| ids.insert(m.id.clone()))
        .take(10000)
        .collect::<Vec<_>>();
    models.sort_unstable_by(|a, b| a.search.cmp(&b.search));
    if models.is_empty() {
        return Err("No compatible models listed");
    }
    Ok(models)
}

#[test]
fn openrouter_preflight_and_routing_apply_to_every_request() -> super::Result<()> {
    use super::Connection;
    use crate::{secrets::Keys, tools::Offer};
    use h_call::{
        generation::{
            Settings,
            router::{ENDPOINT, Routing},
        },
        prompt::*,
        store::*,
    };
    use serde_json::json;
    let tmp = tempfile::tempdir()?;
    let mut db = Store::create(&tmp.path().join("scratch"))?;
    let call = db.new_call("test")?;
    let preset = db.new_preset("test")?;
    let doc = Preset {
        blocks: vec![Block::new(
            1,
            "History",
            Kind::History {
                welcome: String::new(),
            },
        )],
        ..Default::default()
    };
    let route = Route {
        protocol: "openrouter".into(),
        provider: "openrouter".into(),
        endpoint: ENDPOINT.parse().unwrap(),
        model: "fixture/text".into(),
        transport: Transport::Auto,
        websocket: false,
    };
    let revision = db.revise(preset, &doc)?;
    db.bind(
        call,
        &Plan {
            route: route.clone(),
            revision,
            speaker: "id".into(),
            display: "guide".into(),
        },
    )?;
    let mut keys = Keys::new(None);
    let offer = Offer::freeze(&doc, true, vec![])?;
    let input = DraftInput {
        text: "guide me".into(),
        files: vec![],
    };
    for (tools, images) in [(false, false), (true, false), (true, true)] {
        let policy = Routing {
            providers: vec!["p/east".into()],
            zdr: true,
            capabilities: Some(Capabilities {
                tools,
                images,
                video: false,
            }),
        };
        let cfg = Connection {
            route: route.clone(),
            generation: Settings {
                router: Some(policy.clone()),
                effort: Some("low".into()),
                ..Default::default()
            },
            ordered: true,
            chat_video: false,
        };
        let (list, _) = cfg.authorize_save(
            &db,
            &mut keys,
            crate::secrets::Secret::new("fixture".into()),
        )?;
        Connection::save(&mut db, &list)?;
        let access = cfg.authorize(&keys)?;
        let mut options = offer.ledger();
        options.generation = cfg.generation.clone();
        let mut draft = input.clone();
        draft
            .files
            .push(("image/png".into(), b"test-image".to_vec()));
        let result = db.accept_turn(
            call,
            AcceptedInput::New(&draft),
            &Observations::default(),
            1,
            options,
            |turn| Providers::prepare(turn, &offer, &access),
        );
        if !tools || !images {
            assert!(result.is_err());
            assert!(db.selected(call)?.is_none());
        } else {
            let (_a, request) = result?;
            assert_eq!(request.body["provider"], policy.wire());
            assert_eq!(request.body["model"], "fixture/text");
            assert_eq!(request.body["reasoning"], json!({"effort":"low"}));
            assert_eq!(request.body["tool_choice"], "required");
            assert_eq!(request.body["stream"], true);
            assert!(request.body.get("models").is_none());
            assert!(!request.ws);
            let plain = Providers::frame(json!({"messages":[]}), &route, &cfg.generation);
            assert_eq!(plain.body["provider"], policy.wire());
        }
    }
    Ok(())
}
