//! One stateless request format per protocol. Both transports enforce
//! destination authorization and never follow redirects or retry a send.
pub mod catalog;
mod connection;
pub use connection::{Access, Connection};
use h_call::chat::{Response, Stream};
use h_call::{
    prompt::Route,
    store::{Attempt, Error, Result},
};
use reqwest::header::HeaderMap;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::mpsc;

const ORDERED_SPEECH: &str = "Use ordered tool calls for this turn. All dialogue goes in speak, with actions between the spoken lines. Do not respond with plain text.";

pub enum Packet {
    Bytes(Vec<u8>),
    Frame(Vec<u8>),
    Json(Vec<u8>),
    Done,
    Failed,
    TimedOut,
    Rejected(u16, Box<Response>),
}

pub struct Worker {
    pub protocol: String,
    pub rx: mpsc::Receiver<Packet>,
    task: tokio::task::JoinHandle<()>,
}
pub fn decoder(protocol: &str) -> Stream {
    match protocol {
        "openrouter" => Stream::openrouter(),
        "responses" => Stream::responses(),
        "anthropic" => Stream::anthropic(),
        "gemini" => Stream::gemini(),
        _ => Stream::default(),
    }
}
pub fn complete(protocol: &str, body: &[u8], accept: impl Fn(&str, &Value) -> bool) -> Response {
    match protocol {
        "openrouter" => Stream::openrouter_json(body, accept),
        "responses" => Stream::responses_json(body, accept),
        "anthropic" => Stream::anthropic_json(body, accept),
        "gemini" => Stream::gemini_json(body, accept),
        _ => Stream::complete(body, accept),
    }
}
impl Worker {
    /// Cut network I/O first, then journal only bytes already received on
    /// this request's bounded queue. No waiting, dispatch or socket reuse.
    pub fn cancel_into(&mut self, stream: &mut Stream) {
        self.rx.close();
        self.task.abort();
        while let Ok(packet) = self.rx.try_recv() {
            match packet {
                Packet::Bytes(bytes) => stream.feed(&bytes),
                Packet::Frame(bytes) => stream.response_frame(&bytes),
                Packet::Json(data) => {
                    *stream = Stream::cancelled_json(complete(&self.protocol, &data, |_, _| false));
                }
                Packet::Rejected(_, response) => {
                    *stream = Stream::cancelled_json(*response);
                    break;
                }
                Packet::Done | Packet::Failed | Packet::TimedOut => break,
            }
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.rx.close();
        self.task.abort();
    }
}

pub struct Prepared {
    body: Value,
    ws: bool,
    timeout: Duration,
}
pub struct Providers {
    pub(crate) runtime: tokio::runtime::Runtime,
    pub(crate) client: reqwest::Client,
    socket: SocketPool,
}
impl Providers {
    pub fn new() -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        let client = reqwest::Client::builder()
            .no_proxy()
            .retry(reqwest::retry::never())
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(90))
            .build()
            .map_err(|_| Error::Invalid("HTTP initialization failed"))?;
        Ok(Self {
            runtime,
            client,
            socket: Default::default(),
        })
    }
    pub fn rotate(&mut self) {
        self.socket = Default::default()
    }
    pub fn prepare(
        turn: &Attempt,
        offer: &crate::tools::Offer,
        access: &Access,
    ) -> Result<Prepared> {
        let route = &access.route;
        // Check the real destination again. This includes continuations and
        // restrictions on individual prompt variants.
        turn.outbound(route)?;
        turn.generation().check_for(route)?;
        let responses = route.protocol == "responses";
        if route.protocol == "gemini" {
            let mut body = turn.gemini_input(route)?;
            if !offer.tools.is_empty() {
                let functions=offer.tools.iter().map(|(name,e)| {
                    let s=&e.spec;
                    json!({"name":name,"description":s.description,"parametersJsonSchema":s.schema()})
                }).collect::<Vec<_>>();
                body["tools"] = json!([{"functionDeclarations":functions}]);
                if offer.ordered {
                    body["toolConfig"] = json!({"functionCallingConfig":{"mode":"ANY"}});
                }
            }
            return Ok(Self::frame(body, route, turn.generation()));
        }
        if route.protocol == "anthropic" {
            let mut body = turn.anthropic_input(route)?;
            if !offer.tools.is_empty() {
                body["tools"] = json!(offer.tools.iter().map(|(name,e)|{
                    let spec=&e.spec;
                    json!({"name":name,"description":spec.description,"input_schema":spec.schema()})
                }).collect::<Vec<_>>());
                if offer.ordered {
                    if !turn.generation().messages_thinking() {
                        body["tool_choice"] = json!({"type":"any"});
                    } else {
                        // Forced selection is incompatible with thinking on
                        // some models. The controller still requires calls.
                        let mut system = body["system"]
                            .take()
                            .as_array()
                            .cloned()
                            .unwrap_or_default();
                        system.push(json!({"type":"text","text":ORDERED_SPEECH}));
                        body["system"] = Value::Array(system);
                    }
                }
            }
            return Ok(Self::frame(body, route, turn.generation()));
        }
        let mut body = if responses {
            json!({"model":route.model,"store":false,"input":turn.responses_input(route)?})
        } else {
            let messages = turn.chat_messages(route)?;
            if let Some(caps) = turn
                .generation()
                .router
                .as_ref()
                .and_then(|r| r.capabilities)
            {
                if !caps.tools && !offer.tools.is_empty() {
                    return Err(Error::Invalid(
                        "This model does not list tools. Choose a tool model or use plain text with all actions off.",
                    ));
                }
                for part in messages
                    .iter()
                    .filter_map(|m| m["content"].as_array())
                    .flatten()
                {
                    if (part["type"] == "image_url" && !caps.images)
                        || (part["type"] == "video_url" && !caps.video)
                    {
                        return Err(Error::Invalid(
                            "This model does not list support for media in the request",
                        ));
                    }
                }
            }
            if !access.chat_video
                && messages.iter().any(|m| {
                    m["content"]
                        .as_array()
                        .is_some_and(|v| v.iter().any(|p| p["type"] == "video_url"))
                })
            {
                return Err(Error::Invalid("Video input is not enabled for this model"));
            }
            json!({"model":route.model,"messages":messages})
        };
        if !offer.tools.is_empty() {
            body["tools"] = json!(offer.definitions(responses));
            if offer.ordered {
                use h_call::generation::ChatProfile;
                if turn.generation().chat == ChatProfile::Standard {
                    body["tool_choice"] = json!("required");
                } else {
                    // Some Chat hosts accept only automatic tool choice.
                    // This changes the request, never the terminal checks.
                    let messages = body["messages"].as_array_mut().unwrap();
                    if let Some(first) = messages.first_mut().filter(|m| m["role"] == "system")
                        && let Some(text) = first["content"].as_str()
                    {
                        first["content"] = json!(format!("{text}\n\n{ORDERED_SPEECH}"));
                    } else {
                        messages.insert(0, json!({"role":"system","content":ORDERED_SPEECH}));
                    }
                }
            }
        }
        Ok(Self::frame(body, route, turn.generation()))
    }
    fn frame(mut body: Value, route: &Route, g: &h_call::generation::Settings) -> Prepared {
        let ws = route
            .transport
            .websocket(route.protocol == "responses" && route.websocket);
        if ws {
            body["type"] = json!("response.create");
        } else if route.protocol != "gemini" {
            body["stream"] = json!(route.transport != h_call::prompt::Transport::HttpJson);
        }
        connection::options(&mut body, route, g);
        Prepared {
            body,
            ws,
            timeout: g.timeout(),
        }
    }
    pub fn prepare_summary(
        route: &Route,
        params: &h_call::generation::Settings,
        instructions: &str,
        transcript: &str,
    ) -> Result<Prepared> {
        params.check_for(route)?;
        if route.provider == "script" {
            return Err(Error::Invalid(
                "Select a connected model for summary generation",
            ));
        }
        let mut body = json!({"model":route.model});
        let rule = params.prose()?;
        let adjust = |s: &str| -> Result<String> {
            Ok(match &rule {
                Some(rewrite) => rewrite.apply(s)?.into_owned(),
                None => s.to_owned(),
            })
        };
        let instructions = adjust(instructions)?;
        let transcript = adjust(transcript)?;
        let messages = json!([
            {"role":"system","content":instructions},
            {"role":"user","content":transcript}
        ]);
        if route.protocol == "gemini" {
            body = json!({"systemInstruction":{"parts":[{"text":messages[0]["content"]}]},"contents":[{"role":"user","parts":[{"text":transcript}]}]});
        } else if route.protocol == "anthropic" {
            body["system"] = messages[0]["content"].clone();
            body["messages"] = json!([messages[1]]);
        } else if route.protocol == "responses" {
            body["store"] = json!(false);
            body["input"] = messages;
        } else {
            body["messages"] = messages;
        }
        Ok(Self::frame(body, route, params))
    }
    pub fn start(&self, access: &Access, p: Prepared) -> Worker {
        let Prepared { body, ws, timeout } = p;
        let route = &access.route;
        let headers = access.headers.clone();
        let socket = self.socket.clone();
        let (tx, rx) = mpsc::channel(32);
        let target = route.clone();
        let client = self.client.clone();
        let task = self.runtime.spawn(async move {
            let result = tokio::time::timeout(timeout, async {
                if target.provider == "script" {
                    script(&tx, &target.model).await;
                    Ok(())
                } else if ws {
                    websocket(&client, &socket, &tx, &target, headers, body).await
                } else {
                    request(&client, &tx, &target, headers, body)
                        .await
                        .map_err(|_| ())
                }
            })
            .await;
            let _ = tx
                .send(match result {
                    Ok(Ok(())) => Packet::Done,
                    Ok(Err(())) => Packet::Failed,
                    Err(_) => Packet::TimedOut,
                })
                .await;
        });
        Worker {
            rx,
            task,
            protocol: route.protocol.clone(),
        }
    }
}

// reqwest and its sources may include a destination, headers or provider
// text. Only emit fixed categories and numeric IO codes in the test harness.
#[cfg(test)]
fn http_diagnostic(error: &reqwest::Error, received: Option<usize>) -> String {
    use std::error::Error;
    let stage = match received {
        Some(n) => format!("response body after {n} bytes"),
        None => "send or response headers".to_owned(),
    };
    let kind = if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connect"
    } else if error.is_decode() {
        "decode"
    } else if error.is_body() {
        "body"
    } else if error.is_builder() {
        "builder"
    } else {
        "request"
    };
    let mut source = error.source();
    let mut io = None;
    while let Some(cause) = source {
        if let Some(inner) = cause.downcast_ref::<std::io::Error>() {
            io = Some((inner.kind(), inner.raw_os_error()));
        }
        source = cause.source();
    }
    format!("Provider HTTP {stage} failed ({kind}, IO {io:?})")
}

async fn request(
    client: &reqwest::Client,
    tx: &mpsc::Sender<Packet>,
    route: &Route,
    headers: HeaderMap,
    body: Value,
) -> std::result::Result<(), reqwest::Error> {
    let mut url = route.endpoint.clone();
    if route.protocol == "gemini" && route.transport != h_call::prompt::Transport::HttpJson {
        url.set_query(Some("alt=sse"));
    }
    // The outer budget includes the websocket handshake and any pre-send
    // HTTP fallback. Override the shorter shared client limit only on this POST.
    let ceiling = u64::from(h_call::generation::Settings::MAX_TIMEOUT_SECONDS) + 1;
    let mut reply = client
        .post(url)
        .timeout(Duration::from_secs(ceiling))
        .headers(headers)
        .json(&body)
        .send()
        .await
        .inspect_err(|_error| {
            #[cfg(test)]
            eprintln!("{}", http_diagnostic(_error, None));
        })?;
    if !reply.status().is_success() {
        let status = reply.status().as_u16();
        let receipt = tokio::time::timeout(Duration::from_secs(1), async {
            let mut data = Vec::new();
            while let Some(chunk) = reply.chunk().await.ok()? {
                if data.len() + chunk.len() > 64 * 1024 {
                    return None;
                }
                data.extend_from_slice(&chunk);
            }
            Some(data)
        })
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
        let error = Response::http_failure(&receipt);
        let _ = tx.send(Packet::Rejected(status, Box::new(error))).await;
        return Ok(());
    }
    let json = reply
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"))
        });
    let mut data = vec![];
    let mut bytes = 0usize;
    while let Some(chunk) = reply.chunk().await.inspect_err(|_error| {
        #[cfg(test)]
        eprintln!("{}", http_diagnostic(_error, Some(bytes)));
    })? {
        bytes = bytes.saturating_add(chunk.len());
        if bytes > 16 * 1024 * 1024 {
            #[cfg(test)]
            eprintln!("Provider HTTP response exceeded 16 MiB");
            let _ = tx.send(Packet::Failed).await;
            return Ok(());
        }
        if json {
            data.extend_from_slice(&chunk);
        } else if tx.send(Packet::Bytes(chunk.to_vec())).await.is_err() {
            break;
        }
    }
    if json {
        let _ = tx.send(Packet::Json(data)).await;
    }
    Ok(())
}

async fn script(tx: &mpsc::Sender<Packet>, model: &str) {
    let line = if model == "A" {
        "I'm here. Take your time."
    } else {
        "What would you like to talk about?"
    };
    let words: Vec<_> = line.split_inclusive(' ').collect();
    for (index, word) in words.iter().enumerate() {
        let mut args = serde_json::to_string(word).unwrap();
        args.pop();
        args.remove(0);
        if index == 0 {
            args.insert_str(0, "{\"text\":\"");
        }
        if index + 1 == words.len() {
            args.push_str("\"}");
        }
        let mut call = json!({"index":0,"function":{"arguments":args}});
        if index == 0 {
            call["id"] = json!("script-speech");
            call["function"]["name"] = json!("speak");
        }
        let row = json!({"model":model,"choices":[{"delta":{"tool_calls":[call]}}]});
        if tx
            .send(Packet::Bytes(format!("data: {row}\n\n").into_bytes()))
            .await
            .is_err()
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(90)).await;
    }
    let end = json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]});
    let _ = tx
        .send(Packet::Bytes(
            format!("data: {end}\n\ndata: [DONE]\n\n").into_bytes(),
        ))
        .await;
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
type SocketPool = std::sync::Arc<tokio::sync::Mutex<Option<Session>>>;

struct Session {
    route: Route,
    headers: HeaderMap,
    last: std::time::Instant,
    // None records an endpoint which explicitly rejected the upgrade.
    channel: Option<(Socket, String)>,
}
impl Session {
    fn new(route: &Route, headers: HeaderMap, channel: Option<(Socket, String)>) -> Self {
        Self {
            route: route.clone(),
            headers,
            last: std::time::Instant::now(),
            channel,
        }
    }
}

/// The upgrade carried headers only. The actual generation POST still
/// has the frozen destination, credentials, full input and tool grants.
async fn responses_http(
    client: &reqwest::Client,
    tx: &mpsc::Sender<Packet>,
    route: &Route,
    headers: HeaderMap,
    mut body: Value,
) -> std::result::Result<(), ()> {
    body.as_object_mut().ok_or(())?.remove("type");
    body["stream"] = json!(true);
    request(client, tx, route, headers, body)
        .await
        .map_err(|_| ())
}

/// Take the connection out of the pool for the full request. Aborting
/// the task drops it, so unread events can never join a later request.
async fn websocket(
    client: &reqwest::Client,
    pool: &SocketPool,
    tx: &mpsc::Sender<Packet>,
    route: &Route,
    headers: HeaderMap,
    body: Value,
) -> std::result::Result<(), ()> {
    use futures_util::FutureExt;
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};
    let cached = pool
        .lock()
        .await
        .take()
        .filter(|p| p.route == *route && p.headers == headers);
    let ready = match cached {
        Some(Session {
            channel: None,
            last,
            ..
        }) if last.elapsed() < Duration::from_secs(300) => {
            // Do not probe a known HTTP-only endpoint on every follow-up.
            *pool.lock().await = Some(Session {
                route: route.clone(),
                headers: headers.clone(),
                last,
                channel: None,
            });
            return responses_http(client, tx, route, headers, body).await;
        }
        Some(Session {
            channel: Some((mut socket, previous)),
            last,
            ..
        }) if last.elapsed() < Duration::from_secs(60) => {
            // Only borrow an idle socket with no already readable data.
            // A close, half-close or unsolicited frame belongs to the
            // retired request. Discard it *before* writing a new request.
            if socket.next().now_or_never().is_none() {
                Some((socket, previous))
            } else {
                None
            }
        }
        _ => None,
    };
    let (mut socket, previous) = if let Some(channel) = ready {
        channel
    } else {
        let mut url = route.endpoint.clone();
        url.set_scheme(if route.endpoint.scheme() == "https" {
            "wss"
        } else {
            "ws"
        })
        .map_err(|_| ())?;
        let mut req = url.as_str().into_client_request().map_err(|_| ())?;
        req.headers_mut().extend(headers.clone());
        let config = WebSocketConfig::default().max_message_size(Some(16 * 1024 * 1024));
        match tokio_tungstenite::connect_async_with_config(req, Some(config), true).await {
            Ok((socket, _)) => (socket, String::new()),
            Err(tokio_tungstenite::tungstenite::Error::Http(reply)) => {
                let status = reply.status().as_u16();
                if matches!(status, 404 | 405 | 501) {
                    *pool.lock().await = Some(Session::new(route, headers.clone(), None));
                    return responses_http(client, tx, route, headers, body).await;
                }
                // Never follow redirects, negotiate around an auth/rate
                // rejection, or expose an echoed handshake error in UI.
                tx.send(Packet::Rejected(
                    status,
                    Box::new(Response::http_failure(&[])),
                ))
                .await
                .map_err(|_| ())?;
                return Ok(());
            }
            Err(_) => return Err(()),
        }
    };
    // From here onward even a failed send has uncertain acceptance.
    socket
        .send(Message::Text(body.to_string().into()))
        .await
        .map_err(|_| ())?;
    let mut total = 0usize;
    let mut response = None;
    while let Some(frame) = socket.next().await {
        let text = match frame.map_err(|_| ())? {
            Message::Text(text) => text,
            Message::Ping(_) | Message::Pong(_) => continue,
            _ => return Err(()),
        };
        total = total.saturating_add(text.len());
        if total > 16 * 1024 * 1024 {
            return Err(());
        }
        let event: Value = serde_json::from_str(&text).map_err(|_| ())?;
        let kind = event["type"].as_str().ok_or(())?;
        if kind == "response.created" {
            let id = event["response"]["id"].as_str().ok_or(())?;
            if response.is_some() || id.is_empty() || id == previous {
                return Err(());
            }
            response = Some(id.to_owned());
        }
        let id = response.as_ref().ok_or(())?;
        tx.send(Packet::Frame(text.as_bytes().to_vec()))
            .await
            .map_err(|_| ())?;
        match kind {
            "response.completed" if event["response"]["id"] == *id => {
                *pool.lock().await = Some(Session::new(route, headers, Some((socket, id.clone()))));
                return Ok(());
            }
            "response.failed" | "response.incomplete" | "error" => return Ok(()),
            _ => (),
        }
    }
    Err(())
}

#[cfg(test)]
#[test]
fn http_diagnostics_omit_request_details() -> Result<()> {
    let providers = Providers::new()?;
    let url = reqwest::Url::parse("http://127.0.0.1/fixture-private?key=fixture-key").unwrap();
    // Build locally. The invalid header prevents any request.
    let error = providers
        .client
        .post(url.clone())
        .header("x-fixture", "fixture-header\nbad")
        .body("fixture-body")
        .build()
        .unwrap_err()
        .with_url(url);
    let send = http_diagnostic(&error, None);
    let read = http_diagnostic(&error, Some(53));
    assert!(send.contains("builder"));
    assert!(read.contains("response body after 53 bytes"));
    for line in [send, read] {
        assert!(!line.contains("127.0.0.1") && !line.contains("fixture"));
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn cancellation_retains_only_already_received_output_and_usage() -> Result<()> {
    let providers = Providers::new()?;
    for streamed in [false, true] {
        let (tx, rx) = mpsc::channel(4);
        let mut w = Worker {
            protocol: "chat".into(),
            rx,
            task: providers.runtime.spawn(std::future::pending()),
        };
        let part = json!({"tool_calls":[{"index":0,"id":"s","type":"function","function":{"name":"speak","arguments":"{\"text\":\"I heard\"}"}}]});
        let usage = json!({"prompt_tokens":17,"completion_tokens":13});
        let mut stream = decoder(&w.protocol);
        if streamed {
            stream.feed(
                format!(
                    "data: {}\n\n",
                    json!({"choices":[{"delta":part,"finish_reason":"tool_calls"}]})
                )
                .as_bytes(),
            );
            tx.try_send(Packet::Bytes(
                format!(
                    "data: {}\n\ndata: [DONE]\n\n",
                    json!({"choices":[],"usage":usage})
                )
                .into_bytes(),
            ))
            .ok()
            .unwrap();
        } else {
            let body =
                json!({"choices":[{"message":part,"finish_reason":"tool_calls"}],"usage":usage});
            tx.try_send(Packet::Json(body.to_string().into_bytes()))
                .ok()
                .unwrap();
        }
        w.cancel_into(&mut stream);
        assert!(tx.is_closed());
        assert_eq!(stream.usage(), Some(&usage));
        assert_eq!(stream.dialogue(), "I heard");
        assert!(stream.abort(true).calls().is_empty());
    }
    Ok(())
}
