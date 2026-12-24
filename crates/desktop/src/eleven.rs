//! ElevenLabs' timestamped HTTP responses. One task per utterance. The call
//! owns task lifetime and only complete recordings enter the persistent cache.
use crate::secrets::Secret;
use base64::{Engine, engine::general_purpose::STANDARD};
use h_call::{
    captions::Pronunciation,
    playback::Synthesis,
    speech::{Alignment, RATE},
    store::{Error, Result},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::mpsc;
pub mod directory;

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    pub model: String,
    pub voice: String,
    pub dictation: bool,
    pub hint: String,
    pub enabled: bool,
    pub autoplay: bool,
    // A transport preference. Both endpoints accept the same synthesis
    // inputs and produce timestamped PCM in the same cache format.
    pub streaming: bool,
    pub stability: f32,
    pub similarity: f32,
    pub style: f32,
    pub boost: bool,
    pub aliases: String,
    pub cache: bool,
    pub break_ms: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            model: "eleven_multilingual_v2".into(),
            voice: String::new(),
            dictation: false,
            hint: String::new(),
            enabled: false,
            autoplay: false,
            streaming: true,
            stability: 0.5,
            similarity: 0.75,
            style: 0.,
            boost: true,
            aliases: String::new(),
            cache: true,
            break_ms: 500,
        }
    }
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        && !matches!(s, "." | "..")
}
impl Settings {
    pub fn validate(&self) -> Result<Pronunciation> {
        if self.hint.chars().count() > 128 {
            return Err(Error::Invalid("Limit the dictation hint to 128 characters"));
        }
        if self.enabled && (!identifier(&self.voice) || !identifier(&self.model)) {
            return Err(Error::Invalid("Enter a voice ID and speech model ID"));
        }
        if ![self.stability, self.similarity, self.style]
            .into_iter()
            .all(|x| (0.0..=1.0).contains(&x))
            || self.break_ms > 2000
        {
            return Err(Error::Invalid("Invalid synthesis controls"));
        }
        let mut rules = vec![];
        for line in self.aliases.lines().filter(|s| !s.trim().is_empty()) {
            let (from, to) = line
                .split_once('=')
                .ok_or(Error::Invalid("Use one spelling=pronunciation per line"))?;
            rules.push((from.to_owned(), to.to_owned()));
        }
        Pronunciation::new(&rules).map_err(Error::Invalid)
    }
    pub fn has_similarity(&self) -> bool {
        !self.model.starts_with("eleven_v3")
    }
    pub fn has_style_and_boost(&self) -> bool {
        self.has_similarity() && !self.model.starts_with("eleven_v4")
    }
    pub fn synthesis(&self, spoken: &str, prior: Option<&str>) -> Synthesis {
        // Use text continuity. Ephemeral provider request IDs would make a
        // re-synthesized first paragraph invalidate the rest of the cache.
        let continuity = if self.model.starts_with("eleven_v3") {
            None
        } else {
            prior
        };
        let mut voice = json!({"stability":self.stability});
        if self.has_similarity() {
            voice["similarity_boost"] = json!(self.similarity);
        }
        if self.has_style_and_boost() {
            voice["style"] = json!(self.style);
            voice["use_speaker_boost"] = json!(self.boost);
        }
        Synthesis {
            provider: "elevenlabs".into(),
            voice: self.voice.clone(),
            model: self.model.clone(),
            transformed: spoken.to_owned(),
            continuity: json!(continuity),
            parameters: json!({"output_format":"pcm_32000","voice_settings":voice}),
        }
    }
}
fn body(s: &Synthesis) -> serde_json::Value {
    let mut body = json!({"model_id":s.model,"text":s.transformed,"voice_settings":s.parameters["voice_settings"]});
    if s.continuity.is_string() {
        body["previous_text"] = s.continuity.clone()
    }
    body
}

/// A provider can omit one side of a label without invalidating the
/// surrounding audio. Preserve its spelling and position. An empty
/// timestamp interval is ignored by the caption mapper and survives
/// writing and reading JSON without NaN.
#[derive(Deserialize)]
struct Labels {
    #[serde(default)]
    characters: Vec<String>,
    #[serde(default, alias = "characterStartTimesSeconds")]
    character_start_times_seconds: Option<Vec<Option<f64>>>,
    #[serde(default, alias = "characterEndTimesSeconds")]
    character_end_times_seconds: Option<Vec<Option<f64>>>,
}
impl Labels {
    fn alignment(self) -> Option<Alignment> {
        if self.characters.is_empty() {
            return None;
        }
        let starts = self.character_start_times_seconds.unwrap_or_default();
        let ends = self.character_end_times_seconds.unwrap_or_default();
        let (character_start_times_seconds, character_end_times_seconds) =
            (0..self.characters.len())
                .map(|i| match (starts.get(i), ends.get(i)) {
                    (Some(Some(a)), Some(Some(b))) if a < b && *b > 0. && *b <= 180. => (*a, *b),
                    _ => (0., 0.),
                })
                .unzip();
        Some(Alignment {
            characters: self.characters,
            character_start_times_seconds,
            character_end_times_seconds,
        })
    }
}
#[derive(Deserialize)]
struct Packet {
    #[serde(default, alias = "audioBase64")]
    audio_base64: Option<String>,
    #[serde(default)]
    alignment: Option<Labels>,
    #[serde(default, alias = "normalizedAlignment")]
    normalized_alignment: Option<Labels>,
    #[serde(default)]
    error: Option<serde_json::Value>,
}
pub struct Chunk {
    pub pcm: Vec<u8>,
    pub alignment: Option<Alignment>,
}
const MAX_PACKET: usize = 4 * 1024 * 1024;
const MAX_BYTES: usize = 2 * RATE as usize * 180;
#[derive(Default)]
struct Decoder {
    buffered: bool,
    line: Vec<u8>,
    bytes: usize,
    labels: usize,
    wire: usize,
}
type Parse<T> = std::result::Result<T, &'static str>;
impl Decoder {
    fn next(&mut self, bytes: &[u8], end: bool) -> Parse<Option<Chunk>> {
        self.wire = self.wire.saturating_add(bytes.len());
        const MAX_WIRE: usize = 24 * 1024 * 1024;
        let limit = if self.buffered { MAX_WIRE } else { MAX_PACKET };
        if self.wire > MAX_WIRE || self.line.len() + bytes.len() > limit {
            return Err("Speech stream too large");
        }
        self.line.extend_from_slice(bytes);
        if !end {
            return Ok(None);
        }
        if self.line.iter().all(u8::is_ascii_whitespace) {
            self.line.clear();
            return Ok(None);
        }
        let packet: Packet =
            serde_json::from_slice(&self.line).map_err(|_| "Incomplete speech packet")?;
        self.line.clear();
        if packet.error.is_some() {
            return Err("Speech stream failed");
        }
        let pcm = STANDARD
            .decode(packet.audio_base64.unwrap_or_default())
            .map_err(|_| "Invalid speech encoding")?;
        // Original spellings provide direct offsets for dates, initialisms
        // and user pronunciations. A normalized-only stream needs mapping.
        let original = packet.alignment.and_then(Labels::alignment);
        let useful = |a: &Alignment| a.character_end_times_seconds.iter().any(|t| *t > 0.);
        let alignment = if original.as_ref().is_some_and(useful) {
            original
        } else {
            packet
                .normalized_alignment
                .and_then(Labels::alignment)
                .filter(useful)
                .or(original)
        };
        self.labels += alignment.as_ref().map_or(0, |a| a.characters.len());
        self.bytes += pcm.len();
        if self.bytes > MAX_BYTES || self.labels > 32768 {
            return Err("Speech utterance too large");
        }
        if pcm.is_empty() && alignment.is_none() {
            return Err("Empty speech packet");
        }
        Ok(Some(Chunk { pcm, alignment }))
    }
    fn seal(&self) -> Parse<()> {
        if self.bytes == 0 || !self.bytes.is_multiple_of(2) {
            return Err("Speech audio incomplete");
        }
        Ok(())
    }
}
pub enum Event {
    Data(Chunk),
    End(Parse<()>),
}
pub struct Job {
    pub rx: mpsc::Receiver<Event>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.rx.close();
        self.task.abort()
    }
}
pub fn auth(secret: &Secret) -> Parse<reqwest::header::HeaderValue> {
    let mut value =
        reqwest::header::HeaderValue::from_str(secret.as_str()).map_err(|_| "Invalid key")?;
    value.set_sensitive(true);
    Ok(value)
}
fn endpoint(voice: &str, streaming: bool) -> String {
    let transport = if streaming { "/stream" } else { "" };
    format!(
        "https://api.elevenlabs.io/v1/text-to-speech/{voice}{transport}/with-timestamps?output_format=pcm_32000"
    )
}
#[cfg(not(test))]
pub fn start(
    runtime: &tokio::runtime::Runtime,
    client: &reqwest::Client,
    s: &Synthesis,
    key: Secret,
    streaming: bool,
) -> Result<Job> {
    start_at(
        runtime,
        client,
        s,
        key,
        streaming,
        &endpoint(&s.voice, streaming),
    )
}
pub(super) fn start_at(
    runtime: &tokio::runtime::Runtime,
    client: &reqwest::Client,
    s: &Synthesis,
    key: Secret,
    streaming: bool,
    url: &str,
) -> Result<Job> {
    if s.transformed.trim().is_empty() || s.transformed.chars().count() > 5000 {
        return Err(Error::Invalid("Invalid utterance length"));
    }
    let req = client
        .post(url)
        .header("xi-api-key", auth(&key).map_err(Error::Invalid)?)
        .json(&body(s));
    let (tx, rx) = mpsc::channel(4);
    let task = runtime.spawn(async move {
        let result = receive(req, &tx, streaming).await;
        let _ = tx.send(Event::End(result)).await;
    });
    Ok(Job { rx, task })
}
async fn receive(
    req: reqwest::RequestBuilder,
    tx: &mpsc::Sender<Event>,
    streaming: bool,
) -> Parse<()> {
    let mut reply = req
        .send()
        .await
        .map_err(|_| "Could not connect to ElevenLabs")?;
    match reply.status().as_u16() {
        200 => (),
        401 | 403 => return Err("ElevenLabs rejected this key or voice"),
        429 => return Err("ElevenLabs rate limit"),
        _ => return Err("ElevenLabs rejected speech request"),
    }
    let mut decoder = Decoder {
        buffered: !streaming,
        ..Default::default()
    };
    while let Some(data) = reply.chunk().await.map_err(|_| "Speech interrupted")? {
        if !streaming {
            // The conversion endpoint returns one JSON document. A line
            // break in a formatted response is not a packet delimiter.
            decoder.next(&data, false)?;
            continue;
        }
        for part in data.split_inclusive(|b| *b == b'\n') {
            if let Some(chunk) = decoder.next(part, part.ends_with(b"\n"))? {
                tx.send(Event::Data(chunk))
                    .await
                    .map_err(|_| "Speech cancelled")?;
            }
        }
    }
    if let Some(chunk) = decoder.next(&[], true)? {
        tx.send(Event::Data(chunk))
            .await
            .map_err(|_| "Speech cancelled")?;
    }
    decoder.seal()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timing_transports_share_inputs_and_cache_but_bound_packets_differently() {
        let mut s: Settings = serde_json::from_str(r#"{"voice":"abc"}"#).unwrap();
        assert!(s.streaming); // old profiles
        let key = s.synthesis("Listen.", Some("Now."));
        assert!(
            endpoint(&key.voice, s.streaming)
                .ends_with("/abc/stream/with-timestamps?output_format=pcm_32000")
        );
        s.streaming = false;
        assert!(s.synthesis("Listen.", Some("Now.")) == key);
        assert!(
            endpoint(&key.voice, s.streaming)
                .ends_with("/abc/with-timestamps?output_format=pcm_32000")
        );
        let large = vec![b' '; MAX_PACKET + 1];
        assert!(Decoder::default().next(&large, false).is_err());
        let mut buffered = Decoder {
            buffered: true,
            ..Default::default()
        };
        assert!(buffered.next(&large, false).unwrap().is_none());
        assert!(
            buffered
                .next(br#"{"audio_base64":"AAA="}"#, true)
                .unwrap()
                .is_some()
        );
        buffered.seal().unwrap();
        buffered.wire = 24 * 1024 * 1024;
        assert!(buffered.next(b"x", false).is_err());
    }
    #[test]
    fn packet_fragments_odd_samples_tags_and_failure() {
        let mut decoder = Decoder::default();
        let bytes=br#"{"audio_base64":"AA==","alignment":{"characters":["A"],"character_start_times_seconds":[0],"character_end_times_seconds":[0.1]}}"#;
        for b in bytes {
            assert!(decoder.next(&[*b], false).unwrap().is_none())
        }
        let first = decoder.next(b"\r\n", true).unwrap().unwrap();
        assert_eq!(first.pcm, [0]);
        assert_eq!(first.alignment.unwrap().characters, ["A"]);
        assert!(decoder.seal().is_err());
        assert!(decoder.next(b"\n", true).unwrap().is_none());
        assert_eq!(
            decoder
                .next(br#"{"audio_base64":"AQ=="}"#, true)
                .unwrap()
                .unwrap()
                .pcm,
            [1]
        );
        decoder.seal().unwrap();
        assert!(decoder.next(br#"{"error":"rejected"}"#, true).is_err());
        assert!(decoder.next(br#"{"audio_base64":"#, true).is_err());
    }
    #[test]
    fn incomplete_labels_keep_offsets_and_can_fall_back_to_normalized_time() {
        let mut d = Decoder::default();
        let packet = json!({"alignment":{"characters":["a"," ","b"," ","c"],
            "character_start_times_seconds":[0.,0.1,null,0.3,0.4],
            "character_end_times_seconds":[0.1,0.2,0.3,0.4,0.5]}});
        let a = d
            .next(packet.to_string().as_bytes(), true)
            .unwrap()
            .unwrap()
            .alignment
            .unwrap();
        let mapped = Pronunciation::default().apply("a b c");
        let cues = mapped.align(&[a], 16_000, true);
        assert_eq!(cues.len(), 3);
        assert!(cues[1].estimated && !cues[0].estimated && !cues[2].estimated);
        assert_eq!(cues[2].start, 12800);
        let packet = json!({"alignment":{"characters":["A"],"character_start_times_seconds":[0.]},
            "normalized_alignment":{"characters":["A"],"character_start_times_seconds":[0.7],"character_end_times_seconds":[0.8]}});
        let a = d
            .next(packet.to_string().as_bytes(), true)
            .unwrap()
            .unwrap()
            .alignment
            .unwrap();
        assert_eq!(a.character_start_times_seconds, [0.7]);
    }
    #[test]
    fn exact_wire_and_context() {
        let mut settings = Settings {
            enabled: true,
            voice: "id".into(),
            aliases: "HQ = headquarters".into(),
            ..Default::default()
        };
        let spoken = settings.validate().unwrap().apply("At HQ.").spoken;
        let packet = body(&settings.synthesis(&spoken, Some("Here")));
        assert_eq!(packet["text"], "At headquarters.");
        assert_eq!(packet["previous_text"], "Here");
        assert_eq!(packet["voice_settings"]["similarity_boost"], 0.75);
        settings.model = "eleven_v3".into();
        assert!(
            body(&settings.synthesis("Now", Some("Here")))
                .get("previous_text")
                .is_none()
        );
        let key = settings.synthesis("Now", None);
        assert_eq!(body(&key)["voice_settings"], json!({"stability":0.5}));
        settings.boost = false;
        settings.similarity = 0.25;
        assert!(settings.synthesis("Now", Some("Other")) == key);
        settings.model = "eleven_v4_turbo".into();
        assert_eq!(
            body(&settings.synthesis("Now", None))["voice_settings"],
            json!({"stability":0.5,"similarity_boost":0.25})
        );
        settings.voice = "../leak".into();
        assert!(settings.validate().is_err());
    }
}
