//! Pipe ownership never crosses into the session or the audio callback.
//! Correlate exactly one reply per operation. Kill the child on cancellation,
//! invalid output, loss of the parent, stalled pipes or failed heartbeat.
use super::package::Package;
use h_call::store::{Error, Result};
use h_sdk::{Envelope, Reply, Request, SDK, Signal, WIRE_LIMIT};
use serde_json::Value;
use std::{path::PathBuf, process::Stdio, sync::mpsc as sync, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    runtime::Runtime,
    sync::{mpsc, oneshot},
    time::timeout,
};

type Status<T> = std::result::Result<T, &'static str>;
pub enum Event {
    Ready,
    Result(u64, Option<Signal>),
}
pub struct Job {
    pub id: u64,
    pub name: String,
    pub args: Value,
}

pub struct Worker {
    inbox: mpsc::Receiver<Status<Event>>,
    out: mpsc::Sender<Job>,
    quit: oneshot::Sender<()>,
    closed: sync::Receiver<()>,
    #[cfg(test)]
    interrupt: tokio::task::AbortHandle,
}
impl Worker {
    pub fn start(rt: &Runtime, root: PathBuf, package: Package, activation: u64) -> Self {
        let (tx, inbox) = mpsc::channel(4);
        let (out, rx) = mpsc::channel(2);
        let (quit, mut stop) = oneshot::channel();
        let (done, closed) = sync::sync_channel(1);
        let _task=rt.spawn(async move{
            let pinned=package.clone();
            let start=tokio::task::spawn_blocking(move||pinned.verify(&root));
            let files=tokio::select!{biased;
                _=&mut stop=>return,
                v=timeout(Duration::from_secs(8),start)=>match v{
                    Ok(Ok(Ok(files)))=>files,
                    _=>{let _=tx.try_send(Err("Plugin missing or changed. Review its files before enabling."));return}
                }
            };
            let (file,lock)=files;
            let mut program=Command::new(&file);
            program.current_dir(file.parent().unwrap()).env_clear()
                .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
            #[cfg(windows)]
            {
                program.creation_flags(0x0800_0000);
                if let Some(system)=std::env::var_os("SystemRoot"){program.env("SystemRoot",system);}
            }
            let Ok(mut child)=program.spawn() else{let _=tx.try_send(Err("Plugin failed to launch"));return};
            drop(lock);
            let mut pipe=Pipe{activation,request:0,input:child.stdin.take().unwrap(),output:BufReader::new(child.stdout.take().unwrap())};
            let outcome=tokio::select!{biased;
                _=stop=>Ok(()),
                result=pipe.serve(&mut child,package,rx,&tx)=>result
            };
            if let Err(message)=outcome{let _=tx.try_send(Err(message));}
            drop(pipe);
            let _=timeout(Duration::from_millis(500),child.kill()).await;
            let _=done.send(());
        });
        Self {
            inbox,
            out,
            quit,
            closed,
            #[cfg(test)]
            interrupt: _task.abort_handle(),
        }
    }
    #[cfg(test)]
    pub fn crash(&self) {
        self.interrupt.abort()
    }
    pub fn close(self) -> sync::Receiver<()> {
        let _ = self.quit.send(());
        self.closed
    }
    pub fn submit(&self, job: Job) -> Result<()> {
        self.out
            .try_send(job)
            .map_err(|_| Error::Invalid("Plugin busy or unavailable"))
    }
    pub fn poll(&mut self) -> Status<Option<Event>> {
        match self.inbox.try_recv() {
            Ok(v) => v.map(Some),
            Err(mpsc::error::TryRecvError::Empty) => Ok(None),
            Err(mpsc::error::TryRecvError::Disconnected) => {
                Err("Plugin disconnected. Enable it again to retry.")
            }
        }
    }
}
struct Pipe {
    activation: u64,
    request: u64,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}
impl Pipe {
    async fn exchange(&mut self, body: Request) -> Status<Reply> {
        self.request += 1;
        let mut req = serde_json::to_vec(&Envelope {
            activation: self.activation,
            request: self.request,
            body,
        })
        .map_err(|_| "Invalid plugin request")?;
        req.push(b'\n');
        if req.len() > WIRE_LIMIT {
            return Err("Plugin request exceeds limit");
        }
        let mut line = Vec::with_capacity(256);
        timeout(Duration::from_secs(3), async {
            self.input.write_all(&req).await?;
            self.input.flush().await?;
            (&mut self.output)
                .take(WIRE_LIMIT as u64)
                .read_until(b'\n', &mut line)
                .await
        })
        .await
        .map_err(|_| "Plugin stopped responding")?
        .map_err(|_| "Plugin pipe closed")?;
        if !line.ends_with(b"\n") {
            return Err("Incomplete plugin reply");
        }
        let answer: Envelope<Reply> = h_call::chat::strict_json(&line)
            .and_then(|v| serde_json::from_value(v).ok())
            .ok_or("Invalid plugin reply")?;
        if answer.activation != self.activation || answer.request != self.request {
            return Err("Unexpected plugin request ID");
        }
        Ok(answer.body)
    }
    async fn serve(
        &mut self,
        child: &mut Child,
        package: Package,
        mut rx: mpsc::Receiver<Job>,
        tx: &mpsc::Sender<Status<Event>>,
    ) -> Status<()> {
        match self.exchange(Request::Hello { sdk: SDK }).await? {
            Reply::Ready {
                id,
                version,
                sdk: SDK,
            } if package.manifest.id == id && package.manifest.version == version => (),
            _ => return Err("Plugin identity or SDK mismatch"),
        }
        tx.try_send(Ok(Event::Ready))
            .map_err(|_| "Activation retired")?;
        loop {
            tokio::select! {
                _=child.wait()=>return Err("Plugin exited. Enable it again to retry."),
                job=rx.recv()=>{
                    let Some(Job{id,name,args})=job else{return Ok(())};
                    let value=match self.exchange(Request::Apply{tool:name,args}).await?{
                        Reply::Signal(s) if s.valid()=>Some(s),
                        Reply::Rejected=>None,
                        _=>return Err("Invalid stereo signal")
                    };
                    tx.try_send(Ok(Event::Result(id,value))).map_err(|_|"Stale or blocked plugin response")?;
                }
                _=tokio::time::sleep(Duration::from_secs(5))=>{
                    if !matches!(self.exchange(Request::Ping).await?,Reply::Pong){return Err("Plugin heartbeat invalid")}
                }
            }
        }
    }
}
