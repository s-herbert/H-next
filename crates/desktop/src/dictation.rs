//! Explicit, short dictation sessions. Drop the capture on Finish, Cancel,
//! lost focus, call switch, route loss, timeout, or aborted connection.
//! The durable store only sees text if the user accepts it in the composer.
use crate::{eleven::auth, secrets::Secret};
use base64::{Engine, engine::general_purpose::STANDARD};
use cpal::{
    FromSample, Sample, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use futures_util::{SinkExt, StreamExt};
use h_call::store::{Error, Result};
use rtrb::{Consumer, Producer, RingBuffer};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::*},
    },
    time::Duration,
};
use tokio::{
    sync::watch,
    time::{Instant, timeout},
};
use tokio_tungstenite::tungstenite::{
    Message, client::IntoClientRequest, protocol::WebSocketConfig,
};

const RATE: usize = 16_000;
const SEGMENT: usize = RATE / 10;
const MAX_SECS: u64 = 28;
const SERVICE: &str = "wss://api.elevenlabs.io/v1/speech-to-text/realtime?model_id=scribe_v2_realtime&commit_strategy=manual&audio_format=pcm_16000";

#[derive(Clone, Default)]
pub struct Status {
    pub label: &'static str,
    pub words: String,
    pub done: bool,
}
pub struct Session {
    state: watch::Receiver<Status>,
    finish: Arc<AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.finish.store(true, Release);
        self.task.abort();
    }
}
impl Session {
    #[cfg(test)]
    pub(crate) fn simulated(rt: &tokio::runtime::Runtime) -> (Self, Arc<AtomicBool>) {
        let (_, state) = watch::channel(Status::default());
        let finish = Arc::new(AtomicBool::new(false));
        let task = rt.spawn(std::future::pending::<()>());
        (
            Self {
                state,
                finish: finish.clone(),
                task,
            },
            finish,
        )
    }
    pub fn finish(&self) {
        self.finish.store(true, Release)
    }
    pub fn status(&self) -> Status {
        self.state.borrow().clone()
    }
    pub fn start(rt: &tokio::runtime::Runtime, key: Secret, hint: String) -> Self {
        start_at(rt, key, hint, SERVICE, open)
    }
}

struct Input {
    mic: Option<cpal::Stream>,
    samples: Consumer<i16>,
    failed: Arc<AtomicBool>,
}
/// Never open a system microphone in an automated test. The injected
/// stream below still exercises the same downmix, packet and socket code.
fn open(stop: Arc<AtomicBool>) -> Result<Input> {
    if cfg!(test) || stop.load(Acquire) {
        return Err(Error::Cancelled);
    }
    let dev = cpal::default_host()
        .default_input_device()
        .ok_or(Error::Invalid("No microphone available"))?;
    let config = dev
        .default_input_config()
        .map_err(|_| Error::Invalid("Microphone unavailable"))?;
    if !(16_000..=192_000).contains(&config.sample_rate()) || !(1..=16).contains(&config.channels())
    {
        return Err(Error::Invalid("Unsupported microphone configuration"));
    }
    let (producer, samples) = RingBuffer::new(RATE * 2);
    let failed = Arc::new(AtomicBool::new(false));
    let sink = Downmix {
        producer,
        failed: failed.clone(),
        stop: stop.clone(),
        total: 0.,
        phase: 0,
        count: 0,
        rate: config.sample_rate(),
        channels: config.channels() as usize,
    };
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => connect::<f32>(&dev, config.into(), sink),
        cpal::SampleFormat::I16 => connect::<i16>(&dev, config.into(), sink),
        cpal::SampleFormat::I32 => connect::<i32>(&dev, config.into(), sink),
        cpal::SampleFormat::F64 => connect::<f64>(&dev, config.into(), sink),
        _ => return Err(Error::Invalid("Unsupported microphone format")),
    }?;
    if stop.load(Acquire) {
        return Err(Error::Cancelled);
    }
    stream
        .play()
        .map_err(|_| Error::Invalid("Could not start microphone"))?;
    Ok(Input {
        mic: Some(stream),
        samples,
        failed,
    })
}
fn connect<T: SizedSample>(
    dev: &cpal::Device,
    config: cpal::StreamConfig,
    mut sink: Downmix,
) -> Result<cpal::Stream>
where
    f32: FromSample<T>,
{
    let error = sink.failed.clone();
    dev.build_input_stream(
        config,
        move |data: &[T], _| sink.consume(data),
        move |err| {
            if !matches!(err.kind(), cpal::ErrorKind::RealtimeDenied) {
                error.store(true, Release)
            }
        },
        None,
    )
    .map_err(|_| Error::Invalid("Could not open microphone. Check input permissions."))
}
struct Downmix {
    stop: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    rate: u32,
    channels: usize,
    phase: u32,
    count: u32,
    total: f32,
    producer: Producer<i16>,
}
impl Downmix {
    fn consume<T: Sample>(&mut self, frames: &[T])
    where
        f32: FromSample<T>,
    {
        if self.stop.load(Acquire) || self.failed.load(Acquire) {
            return;
        }
        for frame in frames.chunks_exact(self.channels) {
            self.total +=
                frame.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / self.channels as f32;
            self.count += 1;
            self.phase += RATE as u32;
            if self.phase >= self.rate {
                self.phase -= self.rate;
                let pcm = (self.total / self.count as f32 * 32767.).round() as i16;
                self.total = 0.;
                self.count = 0;
                if self.producer.push(pcm).is_err() {
                    self.failed.store(true, Release);
                    return;
                }
            }
        }
    }
}
fn start_at(
    rt: &tokio::runtime::Runtime,
    key: Secret,
    hint: String,
    url: &str,
    source: impl FnOnce(Arc<AtomicBool>) -> Result<Input> + Send + 'static,
) -> Session {
    let (tx, state) = watch::channel(Status {
        label: "Connecting to ElevenLabs…",
        ..Default::default()
    });
    let finish = Arc::new(AtomicBool::new(false));
    let stop = finish.clone();
    let url = url.to_owned();
    let task = rt.spawn(async move {
        let result = timeout(
            Duration::from_secs(MAX_SECS + 30),
            drive(url, key, hint, stop.clone(), &tx, source),
        )
        .await;
        stop.store(true, Release);
        let (label, words) = match result {
            Ok(Ok(s)) if !s.trim().is_empty() => ("Dictated. Review before sending.", s),
            Ok(Ok(_)) => ("No speech detected", String::new()),
            Ok(Err(Error::Invalid(msg))) => (msg, String::new()),
            _ => (
                "Dictation ended. Check the microphone and connection.",
                String::new(),
            ),
        };
        tx.send_replace(Status {
            label,
            words,
            done: true,
        });
    });
    Session {
        state,
        finish,
        task,
    }
}

async fn drive(
    url: String,
    key: Secret,
    hint: String,
    stop: Arc<AtomicBool>,
    tx: &watch::Sender<Status>,
    source: impl FnOnce(Arc<AtomicBool>) -> Result<Input> + Send + 'static,
) -> Result<String> {
    let invalid =
        || Error::Invalid("ElevenLabs dictation failed. Check the key and service access.");
    let mut req = url.into_client_request().map_err(|_| invalid())?;
    req.headers_mut()
        .insert("xi-api-key", auth(&key).map_err(Error::Invalid)?);
    let cfg = WebSocketConfig::default().max_message_size(Some(512 * 1024));
    let (mut ws, _) = timeout(
        Duration::from_secs(10),
        tokio_tungstenite::connect_async_with_config(req, Some(cfg), false),
    )
    .await
    .map_err(|_| invalid())?
    .map_err(|_| invalid())?;
    let started = timeout(Duration::from_secs(5), ws.next())
        .await
        .map_err(|_| invalid())?
        .ok_or_else(invalid)?
        .map_err(|_| invalid())?;
    if event(&started)?["message_type"] != "session_started" {
        return Err(invalid());
    }
    if stop.load(Acquire) {
        return Err(Error::Cancelled);
    }
    let control = stop.clone();
    let mut source = tokio::task::spawn_blocking(move || source(control))
        .await
        .map_err(|_| invalid())??;
    let start = Instant::now();
    let mut last = start;
    let mut update = Status {
        label: "Listening  ·  28 seconds max",
        ..Default::default()
    };
    tx.send_replace(update.clone());
    let mut data = Vec::with_capacity(SEGMENT * 4);
    let mut sent = 0;
    let mut tick = tokio::time::interval(Duration::from_millis(25));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut committed = None;
    let mut settled = String::new();
    loop {
        tokio::select! {
            packet=ws.next()=>{
                let message=packet.ok_or_else(invalid)?.map_err(|_|invalid())?;
                if matches!(message,Message::Ping(_)|Message::Pong(_)){continue}
                let msg=event(&message)?;
                let text=msg["text"].as_str().unwrap_or("");
                if settled.len()+text.len()>65_536{return Err(invalid())}
                match msg["message_type"].as_str(){
                    Some("partial_transcript")=>update.words=format!("{settled}{text}"),
                    Some("committed_transcript")=>{
                        settled.push_str(text);
                        if committed.is_some(){return Ok(settled)}
                        settled.push(' ');
                        update.words=settled.clone();
                    }
                    Some("session_started")|Some("committed_transcript_with_timestamps")=>continue,
                    _=>return Err(invalid()),
                }
                tx.send_replace(update.clone());
            }
            _=tick.tick()=>{
                if let Some(deadline)=committed{
                    if Instant::now()>=deadline{return Err(Error::Invalid("Dictation confirmation timed out"))}
                    continue;
                }
                if source.failed.load(Acquire){return Err(Error::Invalid("Microphone disconnected or audio buffer full"))}
                let ending=stop.load(Acquire)||start.elapsed()>=Duration::from_secs(MAX_SECS);
                if ending{
                    stop.store(true,Release);
                    if let Some(mic)=source.mic.take(){tokio::task::spawn_blocking(move||drop(mic));}
                }
                while let Ok(v)=source.samples.pop(){
                    data.extend_from_slice(&v.to_le_bytes());
                    last=Instant::now();
                    if data.len()>RATE*4 {return Err(Error::Invalid("Audio buffer full"))}
                }
                if !ending && last.elapsed()>Duration::from_secs(3){return Err(Error::Invalid("No microphone data"))}
                // Keep a final packet for manual commit. No manufactured
                // silence and no capture after the user signals Finish.
                if !ending && data.len()<SEGMENT*4{continue}
                if ending && data.is_empty(){return Ok(settled)}
                let n=if ending{data.len()}else{data.len()-SEGMENT*2};
                let mut msg=json!({"message_type":"input_audio_chunk","sample_rate":RATE,"commit":ending,"audio_base_64":STANDARD.encode(&data[..n])});
                if sent==0&&!hint.trim().is_empty(){msg["previous_text"]=json!(hint)}
                sent+=n;
                data.drain(..n);
                let send=ws.send(Message::Text(msg.to_string().into()));
                timeout(Duration::from_secs(3),send).await.map_err(|_|invalid())?.map_err(|_|invalid())?;
                if ending{
                    committed=Some(Instant::now()+Duration::from_secs(10));
                    update.label="Transcribing…";
                    tx.send_replace(update.clone());
                }
            }
        }
    }
}
fn event(msg: &Message) -> Result<Value> {
    let v = msg
        .to_text()
        .map_err(|_| Error::Invalid("Unexpected transcription event"))?;
    serde_json::from_str(v).map_err(|_| Error::Invalid("Unreadable transcription event"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{thread, time::Instant};
    use tokio_tungstenite::tungstenite::accept;
    fn samples(stop: Arc<AtomicBool>) -> Input {
        let (producer, samples) = RingBuffer::new(RATE);
        let failed = Arc::new(AtomicBool::new(false));
        let mut mix = Downmix {
            stop: stop.clone(),
            failed: failed.clone(),
            producer,
            rate: 44_100,
            channels: 2,
            phase: 0,
            total: 0.,
            count: 0,
        };
        mix.consume(&vec![0i16; 44_100]);
        assert_eq!(mix.producer.slots(), RATE / 2);
        Input {
            mic: None,
            samples,
            failed,
        }
    }
    #[test]
    fn bounded_capture_stops_on_overrun_or_revocation() {
        let (producer, mut reader) = RingBuffer::new(4);
        let stop = Arc::new(AtomicBool::new(true));
        let mut mix = Downmix {
            stop: stop.clone(),
            failed: Default::default(),
            producer,
            rate: 48_000,
            channels: 2,
            phase: 0,
            total: 0.,
            count: 0,
        };
        mix.consume(&[1i16; 36]);
        assert!(reader.pop().is_err());
        stop.store(false, Release);
        mix.consume(&[1i16; 36]);
        assert_eq!(reader.slots(), 4);
        assert!(mix.failed.load(Acquire));
    }
    #[test]
    fn partial_replacement_final_commit_and_aborted_streams_do_not_cross() {
        for stage in ["finish", "disconnect", "cancel"] {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .unwrap();
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let url = format!("ws://{}/scribe", listener.local_addr().unwrap());
            let server = thread::spawn(move || {
                let (tcp, _) = listener.accept().unwrap();
                tcp.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
                let mut ws = accept(tcp).unwrap();
                ws.send(Message::Text(
                    json!({"message_type":"session_started"}).to_string().into(),
                ))
                .unwrap();
                let first = event(&ws.read().unwrap()).unwrap();
                assert_eq!(first["sample_rate"], 16000);
                assert_eq!(first["previous_text"], "Optional hint");
                assert_eq!(first["commit"], false);
                assert_eq!(
                    STANDARD
                        .decode(first["audio_base_64"].as_str().unwrap())
                        .unwrap()
                        .len(),
                    12800
                );
                for w in ["te", "test"] {
                    ws.send(Message::Text(
                        json!({"message_type":"partial_transcript","text":w})
                            .to_string()
                            .into(),
                    ))
                    .unwrap();
                }
                if stage == "disconnect" {
                    return;
                }
                if stage == "cancel" {
                    assert!(ws.read().is_err());
                    return;
                }
                let commit = event(&ws.read().unwrap()).unwrap();
                assert_eq!(commit["commit"], true);
                assert!(commit.get("previous_text").is_none());
                assert_eq!(
                    STANDARD
                        .decode(commit["audio_base_64"].as_str().unwrap())
                        .unwrap()
                        .len(),
                    3200
                );
                ws.send(Message::Text(
                    json!({"message_type":"committed_transcript","text":"Test."})
                        .to_string()
                        .into(),
                ))
                .unwrap();
            });
            let job = start_at(
                &rt,
                Secret::new("test-key".into()),
                "Optional hint".into(),
                &url,
                |stop| Ok(samples(stop)),
            );
            let start = Instant::now();
            let stopped = job.finish.clone();
            loop {
                let status = job.status();
                if status.done {
                    if stage == "finish" {
                        assert_eq!(status.words, "Test.")
                    } else {
                        assert!(status.words.is_empty() && stage == "disconnect")
                    }
                    break;
                }
                if status.words == "test" && stage != "disconnect" {
                    if stage == "cancel" {
                        break;
                    }
                    job.finish();
                }
                assert!(start.elapsed() < Duration::from_secs(4));
                thread::sleep(Duration::from_millis(5))
            }
            drop(job);
            assert!(stopped.load(Acquire));
            server.join().unwrap();
        }
    }
}
