//! The gateway is an external destination even when the model has the
//! same name as a local model. Save the routing choice with the attempt.
use super::*;
pub const ENDPOINT: &str = "https://openrouter.ai/api/v1/chat/completions";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Routing {
    /// Empty lets the gateway select a provider for this request. A second
    /// entry explicitly permits a retry *within this list*.
    pub providers: Vec<String>,
    pub zdr: bool,
    /// Only set after the user picks a listed model. A manually entered
    /// slug has no cached metadata, so the gateway must check the request.
    pub capabilities: Option<Capabilities>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Capabilities {
    pub tools: bool,
    pub images: bool,
    pub video: bool,
}

fn slug(s: &str) -> bool {
    s.len() <= 256
        && s.split('/').all(|part| {
            part.as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        })
}

/// Avoid gateway aliases that can select another model, invoke plugins
/// or use saved presets. No model array, plugin suffixes or auto routers.
pub fn concrete_model(s: &str) -> bool {
    let base = s.strip_suffix(":free").unwrap_or(s);
    s.len() <= 256
        && slug(base)
        && base.split_once('/').is_some_and(|(org, model)| {
            !org.eq_ignore_ascii_case("openrouter") && !model.contains('/')
        })
}

impl Routing {
    pub fn check(&self) -> Result<()> {
        if self.providers.len() > 16
            || self.providers.iter().enumerate().any(|(i, p)| {
                !slug(p)
                    || self.providers[..i]
                        .iter()
                        .any(|v| v.eq_ignore_ascii_case(p))
            })
        {
            return Err(Error::Invalid(
                "Use up to 16 distinct OpenRouter provider slugs, separated by commas",
            ));
        }
        Ok(())
    }

    pub fn wire(&self) -> Value {
        use serde_json::json;
        let mut policy = json!({
            "data_collection":"deny",
            "require_parameters":true,
            "allow_fallbacks":self.providers.len()>1
        });
        if self.zdr {
            policy["zdr"] = json!(true);
        }
        if !self.providers.is_empty() {
            policy["only"] = json!(self.providers);
            policy["order"] = json!(self.providers);
        }
        policy
    }
}

#[test]
fn routing_is_bounded_and_retries_require_an_explicit_list() {
    let mut policy = Routing::default();
    assert_eq!(
        policy.wire(),
        serde_json::json!({"data_collection":"deny","require_parameters":true,"allow_fallbacks":false})
    );
    policy.providers.push("service/east".into());
    policy.zdr = true;
    policy.check().unwrap();
    let pinned = policy.wire();
    assert_eq!(pinned["only"], pinned["order"]);
    assert_eq!(pinned["allow_fallbacks"], false);
    assert_eq!(pinned["zdr"], true);
    policy.providers.push("backup".into());
    policy.check().unwrap();
    assert_eq!(policy.wire()["allow_fallbacks"], true);
    policy.providers.push("BACKUP".into());
    assert!(policy.check().is_err());
    for id in [
        "",
        "model",
        "openrouter/auto",
        "openrouter/free",
        "foo/base:online",
        "@preset/foo",
        "../a",
        "org/base?key=x",
        "a/b/c",
    ] {
        assert!(!concrete_model(id), "{id}");
    }
    assert!(concrete_model("org/model-x.0:free"));
}
