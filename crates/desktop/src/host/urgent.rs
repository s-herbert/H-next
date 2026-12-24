//! Optional session shortcuts use a thread message queue, never a keyboard
//! hook. No UI, provider, database or plugin call on this thread.
use super::*;

#[derive(Clone)]
pub(crate) struct Stops {
    latest: Arc<Mutex<Snapshot>>,
    gates: Arc<Gates>,
    turn: Arc<AtomicU64>,
    signal: Arc<AtomicU64>,
}
impl Host {
    pub(crate) fn stops(&self) -> Stops {
        Stops {
            latest: self.latest.clone(),
            gates: self.gates.clone(),
            turn: self.stop_turn.clone(),
            signal: self.stop_signal.clone(),
        }
    }
}
impl Stops {
    pub fn turn(&self) {
        let Ok(state) = self.latest.lock() else {
            return;
        };
        if let Some((turn, _)) = state.active {
            self.turn.store(turn as u64, Ordering::Release);
            if state.replay.is_none() && self.gates.stop_if(VOICE, state.voice_epoch) {
                self.gates.end_tail()
            }
        }
    }
    pub fn signal(&self) {
        let Ok(state) = self.latest.lock() else {
            return;
        };
        if state.plugin.activation != 0 {
            self.signal
                .store(state.plugin.activation, Ordering::Release);
            self.gates.revoke_pair()
        }
    }
}

#[cfg(windows)]
mod registration {
    use super::*;
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        System::Threading::GetCurrentThreadId,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    };

    pub struct Hotkeys {
        owner: u32,
        worker: Option<std::thread::JoinHandle<()>>,
    }
    const TURN: i32 = 1;
    const SIGNAL: i32 = 2;
    impl Hotkeys {
        pub fn register(stops: Stops) -> Result<Self> {
            let (tx, rx) = mpsc::sync_channel(1);
            let handle = std::thread::Builder::new()
                .name("stop-shortcuts".into())
                .spawn(move || {
                    // The same thread owns both registrations. Force creation
                    // of its message queue before publishing the thread id.
                    unsafe {
                        let mut msg = MSG::default();
                        PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
                        let mods = MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT;
                        if RegisterHotKey(null_mut(), TURN, mods, VK_F8.into()) == 0 {
                            return;
                        }
                        if RegisterHotKey(null_mut(), SIGNAL, mods, VK_F9.into()) != 0 {
                            if tx.send(GetCurrentThreadId()).is_ok() {
                                while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                                    if msg.message != WM_HOTKEY {
                                        continue;
                                    }
                                    match msg.wParam as i32 {
                                        TURN => stops.turn(),
                                        SIGNAL => stops.signal(),
                                        _ => {}
                                    }
                                }
                            }
                            UnregisterHotKey(null_mut(), SIGNAL);
                        }
                        UnregisterHotKey(null_mut(), TURN);
                    }
                })?;
            let owner = rx.recv().map_err(|_| {
                Error::Invalid(
                    "The Windows stop shortcuts are unavailable. Neither shortcut was enabled.",
                )
            })?;
            Ok(Self {
                owner,
                worker: Some(handle),
            })
        }
    }
    impl Drop for Hotkeys {
        fn drop(&mut self) {
            if let Some(worker)=self.worker.take() &&
                // Only address our own live thread and its private queue.
                !worker.is_finished() && unsafe{PostThreadMessageW(self.owner,WM_QUIT,0,0)}!=0
            {
                let _ = worker.join();
            }
        }
    }
}
#[cfg(windows)]
pub(crate) use registration::Hotkeys;

#[cfg(not(windows))]
pub(crate) struct Hotkeys;
#[cfg(not(windows))]
impl Hotkeys {
    pub fn register(_: Stops) -> Result<Self> {
        Err(Error::Invalid("Global shortcuts require Windows"))
    }
}
