use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::watch;

static NEXT_OP_ID: AtomicU64 = AtomicU64::new(1);

struct OperationState {
    id: u64,
    aborted: Arc<AtomicBool>,
    finished: AtomicBool,
    cancelled: watch::Sender<bool>,
}

impl OperationState {
    fn new_active() -> Self {
        Self {
            id: NEXT_OP_ID.fetch_add(1, Ordering::Relaxed),
            aborted: Arc::new(AtomicBool::new(false)),
            finished: AtomicBool::new(false),
            cancelled: watch::channel(false).0,
        }
    }

    fn new_idle_sentinel() -> Self {
        let tx = watch::channel(true).0;
        Self {
            id: 0,
            aborted: Arc::new(AtomicBool::new(false)),
            finished: AtomicBool::new(true),
            cancelled: tx,
        }
    }

    fn is_active(&self) -> bool {
        !self.aborted.load(Ordering::SeqCst) && !self.finished.load(Ordering::SeqCst)
    }

    fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        let _ = self.cancelled.send_replace(true);
    }
}

/// Manages per-utterance operation tokens so cancelling or starting a new operation
/// never clears an un-observed abort flag and stale async results cannot leak UI updates,
/// text injection, clipboard writes, history logs, or context memory updates.
#[derive(Clone)]
pub struct VoiceOperations {
    current: Arc<Mutex<Arc<OperationState>>>,
}

impl Default for VoiceOperations {
    fn default() -> Self {
        Self {
            current: Arc::new(Mutex::new(Arc::new(OperationState::new_idle_sentinel()))),
        }
    }
}

#[derive(Clone)]
pub struct VoiceOperationToken {
    state: Arc<OperationState>,
}

impl VoiceOperationToken {
    pub fn id(&self) -> u64 {
        self.state.id
    }

    /// True once this operation has been aborted, superseded by a newer operation, or finished.
    pub fn is_cancelled(&self) -> bool {
        !self.state.is_active()
    }

    #[allow(dead_code)]
    pub fn is_aborted(&self) -> bool {
        self.state.aborted.load(Ordering::SeqCst)
    }

    #[allow(dead_code)]
    pub fn abort_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.state.aborted)
    }

    pub fn cancel_receiver(&self) -> watch::Receiver<bool> {
        self.state.cancelled.subscribe()
    }
}

impl VoiceOperations {
    #[allow(dead_code)]
    pub fn current_token(&self) -> Option<VoiceOperationToken> {
        let current = self.lock();
        current.is_active().then(|| VoiceOperationToken {
            state: Arc::clone(&current),
        })
    }

    pub fn begin(&self) -> VoiceOperationToken {
        let mut current = self.lock();
        if current.is_active() {
            current.abort();
        }
        *current = Arc::new(OperationState::new_active());
        VoiceOperationToken {
            state: Arc::clone(&current),
        }
    }

    #[allow(dead_code)]
    pub fn begin_if(&self, claim: impl FnOnce() -> bool) -> Option<VoiceOperationToken> {
        let mut current = self.lock();
        if !claim() {
            return None;
        }
        if current.is_active() {
            current.abort();
        }
        *current = Arc::new(OperationState::new_active());
        Some(VoiceOperationToken {
            state: Arc::clone(&current),
        })
    }

    #[allow(dead_code)]
    pub fn adopt_token_if(
        &self,
        expected: &VoiceOperationToken,
        claim: impl FnOnce() -> bool,
    ) -> Option<VoiceOperationToken> {
        let current = self.lock();
        if !Arc::ptr_eq(&current, &expected.state) || !current.is_active() || !claim() {
            return None;
        }
        Some(VoiceOperationToken {
            state: Arc::clone(&current),
        })
    }

    pub fn abort_current(&self, cleanup: impl FnOnce()) -> Option<VoiceOperationToken> {
        let current = self.lock();
        let prev = current.is_active().then(|| VoiceOperationToken {
            state: Arc::clone(&current),
        });
        if current.is_active() {
            current.abort();
        }
        cleanup();
        prev
    }

    pub fn cancel_if_current(
        &self,
        operation: &VoiceOperationToken,
        cleanup: impl FnOnce(),
    ) -> bool {
        let current = self.lock();
        if !Arc::ptr_eq(&current, &operation.state) || !current.is_active() {
            return false;
        }
        current.abort();
        cleanup();
        true
    }

    /// Runs `update` serialized against aborts/finishes so no state mutation can land
    /// after this operation has been aborted, superseded, or completed.
    pub fn update_if_active(
        &self,
        operation: &VoiceOperationToken,
        update: impl FnOnce(),
    ) -> bool {
        let _current = self.lock();
        if operation.is_cancelled() {
            return false;
        }
        update();
        true
    }

    pub fn finish(&self, operation: &VoiceOperationToken, on_finish: impl FnOnce()) -> bool {
        let _current = self.lock();
        if operation.is_cancelled() {
            return false;
        }
        operation.state.finished.store(true, Ordering::SeqCst);
        let _ = operation.state.cancelled.send_replace(true);
        on_finish();
        true
    }

    fn lock(&self) -> MutexGuard<'_, Arc<OperationState>> {
        self.current
            .lock()
            .unwrap_or_else(|err| err.into_inner())
    }
}

/// Executes `cleanup` on drop, including when an async task is cancelled mid-await.
pub struct OnDrop<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> OnDrop<F> {
    pub fn new(action: F) -> Self {
        Self(Some(action))
    }
}

impl<F: FnOnce()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        if let Some(action) = self.0.take() {
            action();
        }
    }
}

/// Races an async future against an operation's cancellation watch channel, returning
/// `None` immediately when aborted or superseded.
pub async fn run_cancellable<T, F>(mut cancel_rx: watch::Receiver<bool>, fut: F) -> Option<T>
where
    F: Future<Output = T>,
{
    if *cancel_rx.borrow() {
        return None;
    }
    tokio::pin!(fut);
    tokio::select! {
        biased;
        _ = async {
            while !*cancel_rx.borrow() {
                if cancel_rx.changed().await.is_err() {
                    break;
                }
            }
        } => None,
        res = &mut fut => Some(res),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn aborted_operation_stays_cancelled_after_next_begins() {
        let ops = VoiceOperations::default();
        assert!(ops.current_token().is_none());

        let old = ops.begin();
        assert_ne!(old.id(), 0);
        let _ = ops.abort_current(|| {});
        let new = ops.begin();

        assert!(old.is_cancelled());
        assert!(old.is_aborted());
        assert!(!new.is_cancelled());
        assert!(!new.is_aborted());
        assert_ne!(old.id(), new.id());
    }

    #[test]
    fn beginning_supersedes_unfinished_operation() {
        let ops = VoiceOperations::default();
        let old = ops.begin();
        let new = ops.begin();

        assert!(old.is_cancelled());
        assert!(old.is_aborted());
        assert!(!new.is_cancelled());
    }

    #[test]
    fn stale_operation_cannot_update_finish_or_cancel_newer_operation() {
        let ops = VoiceOperations::default();
        let state = AtomicUsize::new(0);

        let old = ops.begin();
        state.store(1, Ordering::SeqCst);
        let new = ops.begin();
        state.store(2, Ordering::SeqCst);

        assert!(!ops.update_if_active(&old, || {
            state.store(99, Ordering::SeqCst);
        }));
        assert!(!ops.finish(&old, || {
            state.store(88, Ordering::SeqCst);
        }));
        assert!(!ops.cancel_if_current(&old, || {
            state.store(77, Ordering::SeqCst);
        }));
        assert_eq!(state.load(Ordering::SeqCst), 2);
        assert!(!new.is_cancelled());
    }

    #[test]
    fn finish_runs_once_and_ignores_subsequent_cancel() {
        let ops = VoiceOperations::default();
        let op = ops.begin();
        let count = AtomicUsize::new(0);

        assert!(ops.finish(&op, || {
            count.fetch_add(1, Ordering::SeqCst);
        }));
        assert!(!ops.finish(&op, || {
            count.fetch_add(1, Ordering::SeqCst);
        }));
        assert!(!ops.cancel_if_current(&op, || {
            count.fetch_add(1, Ordering::SeqCst);
        }));
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(op.is_cancelled());
        assert!(!op.is_aborted());
    }

    #[test]
    fn no_update_lands_after_abort_returns() {
        for _ in 0..100 {
            let ops = VoiceOperations::default();
            let flag = Arc::new(AtomicUsize::new(1));
            let op = ops.begin();
            let writer = {
                let ops = ops.clone();
                let flag = Arc::clone(&flag);
                std::thread::spawn(move || {
                    for _ in 0..5_000 {
                        if !ops.update_if_active(&op, || {
                            flag.store(2, Ordering::SeqCst);
                        }) {
                            break;
                        }
                        std::thread::yield_now();
                    }
                })
            };
            std::thread::yield_now();
            let _ = ops.abort_current(|| flag.store(0, Ordering::SeqCst));
            writer.join().unwrap();
            assert_eq!(flag.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn run_cancellable_stops_immediately_on_abort_or_supersede() {
        let ops = VoiceOperations::default();
        let aborted = ops.begin();
        let task1 = tokio::spawn(run_cancellable(
            aborted.cancel_receiver(),
            std::future::pending::<i32>(),
        ));
        tokio::task::yield_now().await;
        let _ = ops.abort_current(|| {});
        assert_eq!(task1.await.unwrap(), None);

        let superseded = ops.begin();
        let task2 = tokio::spawn(run_cancellable(
            superseded.cancel_receiver(),
            std::future::pending::<i32>(),
        ));
        tokio::task::yield_now().await;
        let current = ops.begin();
        assert_eq!(task2.await.unwrap(), None);
        assert!(!*current.cancel_receiver().borrow());
    }

    #[tokio::test]
    async fn on_drop_runs_cleanup_when_future_cancelled() {
        let cleaned = Arc::new(AtomicBool::new(false));
        let cleaned_inner = Arc::clone(&cleaned);
        let res = tokio::time::timeout(std::time::Duration::from_millis(5), async move {
            let _guard = OnDrop::new(move || {
                cleaned_inner.store(true, Ordering::SeqCst);
            });
            std::future::pending::<()>().await;
        })
        .await;
        assert!(res.is_err());
        assert!(cleaned.load(Ordering::SeqCst));
    }
}
