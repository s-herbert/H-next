//! Short-lived reads run off the UI and playback threads. Replacing
//! the owning request drops its receiver and interrupts the WAL reader.
use h_call::store::{Error, Result};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

pub(super) struct Query<T> {
    flag: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<T>>,
}
impl<T> Drop for Query<T> {
    fn drop(&mut self) {
        self.flag.store(true, Ordering::Release);
    }
}

impl<T: Send + 'static> Query<T> {
    pub(super) fn start(
        worker: &'static str,
        read: impl FnOnce(Arc<AtomicBool>) -> Result<T> + Send + 'static,
    ) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel(1);
        let flag = Arc::<AtomicBool>::default();
        let cancel = flag.clone();
        std::thread::Builder::new()
            .name(worker.into())
            .spawn(move || {
                let _ = tx.send(read(cancel));
            })?;
        Ok(Self { flag, rx })
    }
    pub(super) fn poll(&self) -> Option<Result<T>> {
        match self.rx.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err(Error::Invalid("Read was interrupted")))
            }
        }
    }
}
