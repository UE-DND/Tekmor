use ochetos_core::command_runner::CancelToken;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use uuid::Uuid;

type StopCallback = Mutex<Option<Box<dyn FnOnce() + Send>>>;

pub struct TerminalSessionHandle {
    pub cancel: CancelToken,
    stop_callback: StopCallback,
}

impl TerminalSessionHandle {
    fn new() -> Self {
        Self {
            cancel: CancelToken::new(),
            stop_callback: Mutex::new(None),
        }
    }

    pub fn set_stop_callback(&self, cb: impl FnOnce() + Send + 'static) {
        *self
            .stop_callback
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Box::new(cb));
    }

    pub fn exited(&self) {
        self.stop_callback
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }

    pub fn stop(&self) {
        self.cancel.cancel();
        let cb = self
            .stop_callback
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(cb) = cb {
            cb();
        }
    }
}

#[derive(Default)]
pub struct ProjectTerminalSessions {
    sessions: HashMap<Uuid, Arc<TerminalSessionHandle>>,
}

impl ProjectTerminalSessions {
    pub fn start(&mut self, project_id: Uuid) -> Arc<TerminalSessionHandle> {
        self.close_project(project_id);
        let handle = Arc::new(TerminalSessionHandle::new());
        self.sessions.insert(project_id, handle.clone());
        handle
    }

    pub fn close_project(&mut self, project_id: Uuid) {
        if let Some(sess) = self.sessions.remove(&project_id) {
            sess.stop();
        }
    }

    /// Stops all active PTY shells on quit with a hard 50ms budget so shutdown never hangs.
    pub fn stop_all_bounded(&mut self) {
        let handles: Vec<Arc<TerminalSessionHandle>> =
            self.sessions.drain().map(|(_, v)| v).collect();
        if handles.is_empty() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let total = handles.len();
        for handle in handles {
            let tx = tx.clone();
            std::thread::spawn(move || {
                handle.stop();
                let _ = tx.send(());
            });
        }
        let deadline = Instant::now() + Duration::from_millis(50);
        for _ in 0..total {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() || rx.recv_timeout(remaining).is_err() {
                break;
            }
        }
    }
}
