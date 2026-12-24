//! Minimal trusted-executable protocol for one revocable stereo source.
//! Version the protocol independently of the package's release number.
use super::*;
use std::io::{self, BufRead, Read, Write};

pub const SDK: u16 = 1;
pub const WIRE_LIMIT: usize = 16 * 1024;
pub const MANIFEST_LIMIT: u64 = 64 * 1024;
pub const MANIFEST_FILE: &str = "manifest.hnext";
pub const PROGRAM_FILE: &str = if cfg!(windows) {
    "backend.exe"
} else {
    "backend"
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u16,
    pub sdk_min: u16,
    pub sdk_max: u16,
    pub id: String,
    pub version: String,
    pub label: String,
    pub summary: String,
    pub capabilities: Vec<Capability>,
    pub tools: Vec<Tool>,
    pub controls: Vec<Control>,
    pub stop: Stop,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    StereoPair,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Control {
    pub label: String,
    pub tool: String,
    pub args: Value,
}
/// Stop is executed by the host even if the backend has hung.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stop {
    pub tool: String,
    pub fade_ms: u32,
}

pub fn label(text: &str, max: usize) -> bool {
    !text.trim().is_empty()
        && text.len() <= max
        && !text
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

impl Manifest {
    pub fn compatible(&self) -> bool {
        self.format == 1 && (self.sdk_min..=self.sdk_max).contains(&SDK)
    }
    pub fn valid(&self) -> bool {
        let mut names = std::collections::HashSet::new();
        let mut controls = std::collections::HashSet::new();
        identifier(&self.id)
            && self.id != "core"
            && self
                .id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c == b'_' || c.is_ascii_digit())
            && self.sdk_min >= 1
            && self.sdk_min <= self.sdk_max
            && self.version.len() <= 48
            && !self.version.is_empty()
            && self
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
            && label(&self.label, 96)
            && label(&self.summary, 1024)
            && self.capabilities == [Capability::StereoPair]
            && self.stop.fade_ms <= 2000
            && (2..=12).contains(&self.tools.len())
            && self
                .tools
                .iter()
                .all(|t| t.name != "speak" && names.insert(t.name.as_str()) && t.valid())
            && self
                .tool(&self.stop.tool)
                .is_some_and(|v| v.fields.is_empty() && !v.replayable)
            && (1..=16).contains(&self.controls.len())
            && self.controls.iter().all(|c| {
                label(&c.label, 96)
                    && controls.insert(&c.label)
                    && c.tool != self.stop.tool
                    && self.tool(&c.tool).is_some_and(|t| t.accepts(&c.args))
            })
    }
    pub fn tool(&self, id: &str) -> Option<&Tool> {
        self.tools.iter().find(|t| t.name == id)
    }
    pub fn variable(&self) -> String {
        format!("{}.status", self.id)
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope<T> {
    pub activation: u64,
    pub request: u64,
    pub body: T,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Hello { sdk: u16 },
    Ping,
    Apply { tool: String, args: Value },
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    Ready {
        id: String,
        version: String,
        sdk: u16,
    },
    Pong,
    Signal(Signal),
    Rejected,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signal {
    pub hz: [f64; 2],
    pub level: f64,
    pub ramp_ms: u32,
    pub status: String,
}
impl Signal {
    pub fn valid(&self) -> bool {
        self.hz.iter().all(|v| (15.0..=2000.0).contains(v))
            && self.level > 0.
            && self.level <= 0.25
            && self.ramp_ms <= 10_000
            && label(&self.status, 240)
    }
}

pub fn serve(manifest: Manifest, apply: impl Fn(&str, &Value) -> Option<Signal>) -> io::Result<()> {
    if !manifest.compatible() || !manifest.valid() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--manifest")
    {
        serde_json::to_writer_pretty(&mut stdout, &manifest)?;
        return stdout.flush();
    }
    let mut line = Vec::with_capacity(256);
    let mut owner = None;
    let mut last = 0;
    loop {
        line.clear();
        if stdin
            .by_ref()
            .take(WIRE_LIMIT as u64)
            .read_until(b'\n', &mut line)?
            == 0
        {
            return Ok(());
        }
        if !line.ends_with(b"\n") {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let Envelope {
            activation,
            request,
            body,
        } = serde_json::from_slice::<Envelope<Request>>(&line)?;
        if owner.is_some_and(|id| id != activation) || request <= last {
            return Err(io::ErrorKind::InvalidData.into());
        }
        last = request;
        let body = match body {
            Request::Hello { sdk: SDK } if owner.is_none() => {
                owner = Some(activation);
                Reply::Ready {
                    id: manifest.id.clone(),
                    version: manifest.version.clone(),
                    sdk: SDK,
                }
            }
            Request::Ping if owner.is_some() => Reply::Pong,
            Request::Apply { tool, args }
                if owner.is_some()
                    && tool != manifest.stop.tool
                    && manifest.tool(&tool).is_some_and(|t| t.accepts(&args)) =>
            {
                apply(&tool, &args)
                    .filter(Signal::valid)
                    .map_or(Reply::Rejected, Reply::Signal)
            }
            _ => Reply::Rejected,
        };
        serde_json::to_writer(
            &mut stdout,
            &Envelope {
                activation,
                request,
                body,
            },
        )?;
        stdout.write_all(b"\n")?;
        stdout.flush()?;
    }
}
