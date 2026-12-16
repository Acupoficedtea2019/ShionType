use super::bus::AppSnapshot;
use crate::audio::AudioStopResult;
use crate::domain::TriggerMode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

const DEBOUNCE: Duration = Duration::from_millis(30);
const RELEASE_GRACE: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoordinatorStage {
    Idle,
    Recording { op_id: u64, trigger: TriggerMode },
    Processing { op_id: u64, trigger: TriggerMode },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingStart {
    Hold,
    Toggle,
    Review,
}

#[derive(Debug, Clone, Copy)]
struct PendingRelease {
    deadline: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoordinatorEffect {
    Start {
        trigger: TriggerMode,
        report_error_toast: bool,
    },
    Stop {
        op_id: u64,
        auto_polish: bool,
    },
    Cancel {
        op_id: Option<u64>,
    },
    OpenReview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoordinatorInput {
    HoldDown {
        received_at: Instant,
        external: bool,
    },
    HoldUp {
        received_at: Instant,
    },
    TogglePress {
        received_at: Instant,
        external: bool,
    },
    ToggleConfirmEnd,
    ManualToggle {
        auto_polish_if_stop: bool,
    },
    ExplicitStart {
        trigger: TriggerMode,
    },
    ExplicitStop {
        auto_polish: bool,
    },
    Cancel,
    ReviewToggle,
}

/// Pure, side-effect-free lifecycle state machine governing all voice input entry points.
///
/// Implements Scheme A (Handy semantics): inputs arriving while the ASR/LLM pipeline is
/// draining (`Processing`) are queued/remembered rather than dropped or forcibly killing
/// the in-flight utterance, while an explicit `Cancel` immediately aborts any active work
/// and clears any queued start.
pub struct CoordinatorState {
    pub stage: CoordinatorStage,
    last_press: Option<Instant>,
    pending_release: Option<PendingRelease>,
    pending_start: Option<PendingStart>,
}

impl Default for CoordinatorState {
    fn default() -> Self {
        Self::new()
    }
}

impl CoordinatorState {
    pub fn new() -> Self {
        Self {
            stage: CoordinatorStage::Idle,
            last_press: None,
            pending_release: None,
            pending_start: None,
        }
    }

    pub fn grace_deadline(&self) -> Option<Instant> {
        self.pending_release.map(|p| p.deadline)
    }

    pub fn reset_to_idle(&mut self) {
        self.stage = CoordinatorStage::Idle;
        self.pending_release = None;
        self.pending_start = None;
    }

    pub fn on_input(&mut self, input: CoordinatorInput) -> Option<CoordinatorEffect> {
        match input {
            CoordinatorInput::HoldDown {
                received_at,
                external,
            } => {
                if self.pending_release.is_some() {
                    self.pending_release = None;
                    return None;
                }
                if !external
                    && self
                        .last_press
                        .is_some_and(|t| received_at.saturating_duration_since(t) < DEBOUNCE)
                {
                    return None;
                }
                self.last_press = Some(received_at);

                match self.stage {
                    CoordinatorStage::Idle => Some(CoordinatorEffect::Start {
                        trigger: TriggerMode::Hold,
                        report_error_toast: true,
                    }),
                    CoordinatorStage::Processing { .. } => {
                        match self.pending_start {
                            None => self.pending_start = Some(PendingStart::Hold),
                            Some(PendingStart::Toggle) => self.pending_start = None,
                            Some(PendingStart::Hold | PendingStart::Review) => {}
                        }
                        None
                    }
                    CoordinatorStage::Recording { .. } => None,
                }
            }
            CoordinatorInput::HoldUp { received_at } => {
                let is_hold_recording = matches!(
                    self.stage,
                    CoordinatorStage::Recording {
                        trigger: TriggerMode::Hold,
                        ..
                    }
                );
                let is_pending_hold = matches!(self.stage, CoordinatorStage::Processing { .. })
                    && self.pending_start == Some(PendingStart::Hold);

                if (is_hold_recording || is_pending_hold) && self.pending_release.is_none() {
                    self.pending_release = Some(PendingRelease {
                        deadline: received_at + RELEASE_GRACE,
                    });
                }
                None
            }
            CoordinatorInput::TogglePress {
                received_at,
                external,
            } => {
                if !external
                    && self
                        .last_press
                        .is_some_and(|t| received_at.saturating_duration_since(t) < DEBOUNCE)
                {
                    return None;
                }
                self.last_press = Some(received_at);

                match self.stage {
                    CoordinatorStage::Idle => Some(CoordinatorEffect::Start {
                        trigger: TriggerMode::Toggle,
                        report_error_toast: true,
                    }),
                    CoordinatorStage::Recording { op_id, .. } => {
                        self.pending_release = None;
                        self.stage = CoordinatorStage::Processing {
                            op_id,
                            trigger: TriggerMode::Toggle,
                        };
                        Some(CoordinatorEffect::Stop {
                            op_id,
                            auto_polish: true,
                        })
                    }
                    CoordinatorStage::Processing { .. } => {
                        self.pending_start = match self.pending_start {
                            None => Some(PendingStart::Toggle),
                            Some(PendingStart::Toggle) => None,
                            Some(other) => Some(other),
                        };
                        None
                    }
                }
            }
            CoordinatorInput::ToggleConfirmEnd => {
                if let CoordinatorStage::Recording {
                    op_id,
                    trigger: TriggerMode::Toggle,
                } = self.stage
                {
                    self.pending_release = None;
                    self.stage = CoordinatorStage::Processing {
                        op_id,
                        trigger: TriggerMode::Toggle,
                    };
                    Some(CoordinatorEffect::Stop {
                        op_id,
                        auto_polish: true,
                    })
                } else {
                    None
                }
            }
            CoordinatorInput::ManualToggle {
                auto_polish_if_stop,
            } => match self.stage {
                CoordinatorStage::Idle => Some(CoordinatorEffect::Start {
                    trigger: TriggerMode::Hold,
                    report_error_toast: true,
                }),
                CoordinatorStage::Recording { op_id, trigger } => {
                    self.pending_release = None;
                    self.stage = CoordinatorStage::Processing { op_id, trigger };
                    Some(CoordinatorEffect::Stop {
                        op_id,
                        auto_polish: auto_polish_if_stop,
                    })
                }
                CoordinatorStage::Processing { op_id, .. } => {
                    self.pending_release = None;
                    self.pending_start = None;
                    self.stage = CoordinatorStage::Idle;
                    Some(CoordinatorEffect::Cancel { op_id: Some(op_id) })
                }
            },
            CoordinatorInput::ExplicitStart { trigger } => match self.stage {
                CoordinatorStage::Idle => Some(CoordinatorEffect::Start {
                    trigger,
                    report_error_toast: false,
                }),
                CoordinatorStage::Processing { .. } => {
                    self.pending_start = Some(match trigger {
                        TriggerMode::Hold => PendingStart::Hold,
                        TriggerMode::Toggle => PendingStart::Toggle,
                        TriggerMode::Review => PendingStart::Review,
                    });
                    None
                }
                CoordinatorStage::Recording { .. } => None,
            },
            CoordinatorInput::ExplicitStop { auto_polish } => match self.stage {
                CoordinatorStage::Recording { op_id, trigger } => {
                    self.pending_release = None;
                    self.stage = CoordinatorStage::Processing { op_id, trigger };
                    Some(CoordinatorEffect::Stop { op_id, auto_polish })
                }
                CoordinatorStage::Idle | CoordinatorStage::Processing { .. } => None,
            },
            CoordinatorInput::Cancel => {
                self.pending_release = None;
                self.pending_start = None;
                let op_id = match self.stage {
                    CoordinatorStage::Idle => None,
                    CoordinatorStage::Recording { op_id, .. }
                    | CoordinatorStage::Processing { op_id, .. } => Some(op_id),
                };
                self.stage = CoordinatorStage::Idle;
                Some(CoordinatorEffect::Cancel { op_id })
            }
            CoordinatorInput::ReviewToggle => Some(CoordinatorEffect::OpenReview),
        }
    }

    pub fn on_grace_expired(&mut self) -> Option<CoordinatorEffect> {
        let _pending = self.pending_release.take()?;
        match self.stage {
            CoordinatorStage::Recording {
                op_id,
                trigger: TriggerMode::Hold,
            } => {
                self.stage = CoordinatorStage::Processing {
                    op_id,
                    trigger: TriggerMode::Hold,
                };
                Some(CoordinatorEffect::Stop {
                    op_id,
                    auto_polish: true,
                })
            }
            CoordinatorStage::Processing { .. } => {
                if self.pending_start == Some(PendingStart::Hold) {
                    self.pending_start = None;
                }
                None
            }
            _ => None,
        }
    }

    pub fn on_start_outcome(&mut self, started_op_id: Option<u64>, trigger: TriggerMode) {
        if let Some(op_id) = started_op_id {
            self.stage = CoordinatorStage::Recording { op_id, trigger };
        } else if matches!(self.stage, CoordinatorStage::Idle) {
            self.pending_release = None;
        }
    }

    pub fn on_processing_finished(&mut self, finished_op_id: u64) -> Option<CoordinatorEffect> {
        let matches_active = matches!(
            self.stage,
            CoordinatorStage::Processing { op_id, .. } | CoordinatorStage::Recording { op_id, .. }
                if op_id == finished_op_id
        );
        if !matches_active {
            return None;
        }
        self.stage = CoordinatorStage::Idle;
        self.pending_release = None;
        match self.pending_start.take() {
            Some(PendingStart::Hold) => Some(CoordinatorEffect::Start {
                trigger: TriggerMode::Hold,
                report_error_toast: true,
            }),
            Some(PendingStart::Toggle) => Some(CoordinatorEffect::Start {
                trigger: TriggerMode::Toggle,
                report_error_toast: true,
            }),
            Some(PendingStart::Review) => Some(CoordinatorEffect::Start {
                trigger: TriggerMode::Review,
                report_error_toast: false,
            }),
            None => None,
        }
    }
}

enum CoordinatorCommand {
    Input {
        input: CoordinatorInput,
        snapshot_reply: Option<SyncSender<Result<AppSnapshot, String>>>,
        stop_reply: Option<SyncSender<Result<AudioStopResult, String>>>,
    },
    ProcessingFinished {
        op_id: u64,
    },
}

/// Single-threaded actor coordinating all voice capture lifecycle transitions over `mpsc`.
/// Slow ASR decoding & LLM polishing execute asynchronously off this thread and notify
/// [`TranscriptionCoordinator::notify_processing_finished`] on completion.
#[derive(Clone)]
pub struct TranscriptionCoordinator {
    tx: Sender<CoordinatorCommand>,
}

fn panic_payload_to_string(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

fn record_coordinator_panic(app: &AppHandle, context: &str, payload: &(dyn std::any::Any + Send)) -> String {
    let msg = panic_payload_to_string(payload);
    if let Some(st) = app.try_state::<super::AppState>() {
        st.bus
            .append_diag(&format!("[coordinator] PANIC in {context}: {msg}"));
    }
    msg
}

impl TranscriptionCoordinator {
    pub fn new(app: AppHandle) -> Self {
        let (tx, rx): (Sender<CoordinatorCommand>, Receiver<CoordinatorCommand>) = mpsc::channel();
        let _ = thread::Builder::new()
            .name("shion-transcription-coordinator".to_string())
            .spawn(move || {
                let mut state = CoordinatorState::new();
                loop {
                    let cmd = if let Some(deadline) = state.grace_deadline() {
                        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                            Ok(c) => c,
                            Err(RecvTimeoutError::Timeout) => {
                                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                                    || {
                                        if let Some(effect) = state.on_grace_expired() {
                                            run_effect(&app, &mut state, effect, None, None);
                                        }
                                    },
                                ));
                                if let Err(payload) = res {
                                    record_coordinator_panic(&app, "grace_expired", payload.as_ref());
                                    state.reset_to_idle();
                                }
                                continue;
                            }
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    } else {
                        match rx.recv() {
                            Ok(c) => c,
                            Err(_) => break,
                        }
                    };

                    match cmd {
                        CoordinatorCommand::Input {
                            input,
                            snapshot_reply,
                            stop_reply,
                        } => {
                            let err_snapshot_reply = snapshot_reply.clone();
                            let err_stop_reply = stop_reply.clone();
                            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                if let Some(effect) = state.on_input(input) {
                                    run_effect(
                                        &app,
                                        &mut state,
                                        effect,
                                        snapshot_reply,
                                        stop_reply,
                                    );
                                } else {
                                    if let Some(reply) = snapshot_reply {
                                        let _ = reply.send(app.state::<super::AppState>().bus.snapshot());
                                    }
                                    if let Some(reply) = stop_reply {
                                        let _ = reply.send(Ok(AudioStopResult {
                                            sample_count: 0,
                                            duration_ms: 0,
                                            max_peak: 0.0,
                                        }));
                                    }
                                }
                            }));
                            if let Err(payload) = res {
                                let msg = record_coordinator_panic(&app, "input", payload.as_ref());
                                state.reset_to_idle();
                                if let Some(reply) = err_snapshot_reply {
                                    let _ = reply.try_send(Err(format!(
                                        "语音调度内部异常（已自动恢复）: {msg}"
                                    )));
                                }
                                if let Some(reply) = err_stop_reply {
                                    let _ = reply.try_send(Err(format!(
                                        "语音调度内部异常（已自动恢复）: {msg}"
                                    )));
                                }
                            }
                        }
                        CoordinatorCommand::ProcessingFinished { op_id } => {
                            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                if let Some(effect) = state.on_processing_finished(op_id) {
                                    run_effect(&app, &mut state, effect, None, None);
                                }
                            }));
                            if let Err(payload) = res {
                                record_coordinator_panic(
                                    &app,
                                    "processing_finished",
                                    payload.as_ref(),
                                );
                                state.reset_to_idle();
                            }
                        }
                    }
                }
            });

        Self { tx }
    }

    pub fn send_input(&self, input: CoordinatorInput) -> bool {
        self.tx
            .send(CoordinatorCommand::Input {
                input,
                snapshot_reply: None,
                stop_reply: None,
            })
            .is_ok()
    }

    pub fn send_for_snapshot(&self, input: CoordinatorInput) -> Result<AppSnapshot, String> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.tx
            .send(CoordinatorCommand::Input {
                input,
                snapshot_reply: Some(reply_tx),
                stop_reply: None,
            })
            .map_err(|_| "transcription coordinator channel closed".to_string())?;
        reply_rx
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| "transcription coordinator timed out".to_string())?
    }

    pub fn send_for_stop(&self, input: CoordinatorInput) -> Result<AudioStopResult, String> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.tx
            .send(CoordinatorCommand::Input {
                input,
                snapshot_reply: None,
                stop_reply: Some(reply_tx),
            })
            .map_err(|_| "transcription coordinator channel closed".to_string())?;
        reply_rx
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| "transcription coordinator timed out".to_string())?
    }

    pub fn notify_processing_finished(&self, op_id: u64) {
        let _ = self
            .tx
            .send(CoordinatorCommand::ProcessingFinished { op_id });
    }
}

fn run_effect(
    app: &AppHandle,
    state: &mut CoordinatorState,
    effect: CoordinatorEffect,
    snapshot_reply: Option<SyncSender<Result<AppSnapshot, String>>>,
    stop_reply: Option<SyncSender<Result<AudioStopResult, String>>>,
) {
    let st = app.state::<super::AppState>();
    match effect {
        CoordinatorEffect::Start {
            trigger,
            report_error_toast,
        } => {
            let res = st
                .dictation
                .execute_start_operation(app, trigger, report_error_toast);
            match res {
                Ok((op_id, snap)) => {
                    state.on_start_outcome(Some(op_id), trigger);
                    if let Some(reply) = snapshot_reply {
                        let _ = reply.send(Ok(snap));
                    }
                }
                Err(err) => {
                    state.on_start_outcome(None, trigger);
                    if let Some(reply) = snapshot_reply {
                        let _ = reply.send(Err(err));
                    }
                }
            }
            if let Some(reply) = stop_reply {
                let _ = reply.send(Ok(AudioStopResult {
                    sample_count: 0,
                    duration_ms: 0,
                    max_peak: 0.0,
                }));
            }
        }
        CoordinatorEffect::Stop { op_id, auto_polish } => {
            let stop_res = st
                .dictation
                .execute_stop_operation(app, op_id, auto_polish);
            if let Some(reply) = stop_reply {
                let _ = reply.send(stop_res);
            }
            if let Some(reply) = snapshot_reply {
                let _ = reply.send(st.bus.snapshot());
            }
        }
        CoordinatorEffect::Cancel { .. } => {
            let cancel_res = st.dictation.execute_cancel_operation(app);
            if let Some(reply) = stop_reply {
                let _ = reply.send(cancel_res);
            }
            if let Some(reply) = snapshot_reply {
                let _ = reply.send(st.bus.snapshot());
            }
        }
        CoordinatorEffect::OpenReview => {
            st.dictation.handle_review_hotkey(app, &st.bus);
            if let Some(reply) = snapshot_reply {
                let _ = reply.send(st.bus.snapshot());
            }
            if let Some(reply) = stop_reply {
                let _ = reply.send(Ok(AudioStopResult {
                    sample_count: 0,
                    duration_ms: 0,
                    max_peak: 0.0,
                }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn hold_press_and_release_transitions_idle_recording_processing_idle() {
        let mut s = CoordinatorState::new();
        let t0 = Instant::now();

        let eff = s.on_input(CoordinatorInput::HoldDown {
            received_at: t0,
            external: false,
        });
        assert_eq!(
            eff,
            Some(CoordinatorEffect::Start {
                trigger: TriggerMode::Hold,
                report_error_toast: true
            })
        );
        s.on_start_outcome(Some(10), TriggerMode::Hold);
        assert_eq!(
            s.stage,
            CoordinatorStage::Recording {
                op_id: 10,
                trigger: TriggerMode::Hold
            }
        );

        assert!(s
            .on_input(CoordinatorInput::HoldUp {
                received_at: t0 + ms(300)
            })
            .is_none());
        assert!(s.grace_deadline().is_some());

        let stop = s.on_grace_expired();
        assert_eq!(
            stop,
            Some(CoordinatorEffect::Stop {
                op_id: 10,
                auto_polish: true
            })
        );
        assert_eq!(
            s.stage,
            CoordinatorStage::Processing {
                op_id: 10,
                trigger: TriggerMode::Hold
            }
        );

        assert!(s.on_processing_finished(10).is_none());
        assert_eq!(s.stage, CoordinatorStage::Idle);
    }

    #[test]
    fn hold_autorepeat_within_grace_cancels_release() {
        let mut s = CoordinatorState::new();
        let t0 = Instant::now();
        s.on_input(CoordinatorInput::HoldDown {
            received_at: t0,
            external: false,
        });
        s.on_start_outcome(Some(1), TriggerMode::Hold);

        assert!(s
            .on_input(CoordinatorInput::HoldUp {
                received_at: t0 + ms(200)
            })
            .is_none());
        assert!(s.grace_deadline().is_some());

        assert!(s
            .on_input(CoordinatorInput::HoldDown {
                received_at: t0 + ms(210),
                external: false,
            })
            .is_none());
        assert!(s.grace_deadline().is_none());
        assert!(matches!(s.stage, CoordinatorStage::Recording { .. }));
    }

    #[test]
    fn scheme_a_hold_during_processing_starts_after_drain_only_if_still_held() {
        let mut s = CoordinatorState::new();
        let t0 = Instant::now();
        s.on_input(CoordinatorInput::HoldDown {
            received_at: t0,
            external: false,
        });
        s.on_start_outcome(Some(1), TriggerMode::Hold);
        s.on_input(CoordinatorInput::HoldUp {
            received_at: t0 + ms(200),
        });
        s.on_grace_expired();
        assert!(matches!(s.stage, CoordinatorStage::Processing { op_id: 1, .. }));

        assert!(s
            .on_input(CoordinatorInput::HoldDown {
                received_at: t0 + ms(400),
                external: false,
            })
            .is_none());

        let next = s.on_processing_finished(1);
        assert_eq!(
            next,
            Some(CoordinatorEffect::Start {
                trigger: TriggerMode::Hold,
                report_error_toast: true
            })
        );
        s.on_start_outcome(Some(2), TriggerMode::Hold);
        assert_eq!(
            s.stage,
            CoordinatorStage::Recording {
                op_id: 2,
                trigger: TriggerMode::Hold
            }
        );
    }

    #[test]
    fn scheme_a_hold_released_before_drain_nets_noop() {
        let mut s = CoordinatorState::new();
        let t0 = Instant::now();
        s.on_input(CoordinatorInput::HoldDown {
            received_at: t0,
            external: false,
        });
        s.on_start_outcome(Some(1), TriggerMode::Hold);
        s.on_input(CoordinatorInput::HoldUp {
            received_at: t0 + ms(200),
        });
        s.on_grace_expired();

        s.on_input(CoordinatorInput::HoldDown {
            received_at: t0 + ms(400),
            external: false,
        });
        s.on_input(CoordinatorInput::HoldUp {
            received_at: t0 + ms(700),
        });
        assert!(s.on_grace_expired().is_none());
        assert!(s.on_processing_finished(1).is_none());
        assert_eq!(s.stage, CoordinatorStage::Idle);
    }

    #[test]
    fn scheme_a_toggle_during_processing_queues_and_second_tap_cancels() {
        let mut s = CoordinatorState::new();
        let t0 = Instant::now();
        assert_eq!(
            s.on_input(CoordinatorInput::TogglePress {
                received_at: t0,
                external: false
            }),
            Some(CoordinatorEffect::Start {
                trigger: TriggerMode::Toggle,
                report_error_toast: true
            })
        );
        s.on_start_outcome(Some(5), TriggerMode::Toggle);
        assert_eq!(
            s.on_input(CoordinatorInput::TogglePress {
                received_at: t0 + ms(300),
                external: false
            }),
            Some(CoordinatorEffect::Stop {
                op_id: 5,
                auto_polish: true
            })
        );

        // First tap queues Toggle; second tap cancels queued Toggle cleanly.
        assert!(s
            .on_input(CoordinatorInput::TogglePress {
                received_at: t0 + ms(450),
                external: false
            })
            .is_none());
        assert!(s
            .on_input(CoordinatorInput::TogglePress {
                received_at: t0 + ms(600),
                external: false
            })
            .is_none());
        assert!(s.on_processing_finished(5).is_none());
        assert_eq!(s.stage, CoordinatorStage::Idle);

        // Single tap during Processing drains into Toggle Start.
        s.stage = CoordinatorStage::Processing {
            op_id: 6,
            trigger: TriggerMode::Toggle,
        };
        assert!(s
            .on_input(CoordinatorInput::TogglePress {
                received_at: t0 + ms(800),
                external: false
            })
            .is_none());
        assert_eq!(
            s.on_processing_finished(6),
            Some(CoordinatorEffect::Start {
                trigger: TriggerMode::Toggle,
                report_error_toast: true
            })
        );
    }

    #[test]
    fn cancel_during_processing_aborts_immediately_and_clears_pending_start() {
        let mut s = CoordinatorState::new();
        let t0 = Instant::now();
        s.stage = CoordinatorStage::Processing {
            op_id: 42,
            trigger: TriggerMode::Hold,
        };
        s.on_input(CoordinatorInput::HoldDown {
            received_at: t0,
            external: false,
        });
        assert_eq!(
            s.on_input(CoordinatorInput::Cancel),
            Some(CoordinatorEffect::Cancel { op_id: Some(42) })
        );
        assert_eq!(s.stage, CoordinatorStage::Idle);
        assert!(s.on_processing_finished(42).is_none());
    }

    #[test]
    fn stale_processing_finished_from_old_op_is_ignored() {
        let mut s = CoordinatorState::new();
        s.stage = CoordinatorStage::Recording {
            op_id: 99,
            trigger: TriggerMode::Hold,
        };
        assert!(s.on_processing_finished(42).is_none());
        assert_eq!(
            s.stage,
            CoordinatorStage::Recording {
                op_id: 99,
                trigger: TriggerMode::Hold
            }
        );
    }

    #[test]
    fn manual_toggle_cancels_processing_and_stops_recording() {
        let mut s = CoordinatorState::new();
        s.stage = CoordinatorStage::Recording {
            op_id: 11,
            trigger: TriggerMode::Hold,
        };
        assert_eq!(
            s.on_input(CoordinatorInput::ManualToggle {
                auto_polish_if_stop: true
            }),
            Some(CoordinatorEffect::Stop {
                op_id: 11,
                auto_polish: true
            })
        );
        assert_eq!(
            s.on_input(CoordinatorInput::ManualToggle {
                auto_polish_if_stop: true
            }),
            Some(CoordinatorEffect::Cancel { op_id: Some(11) })
        );
        assert_eq!(s.stage, CoordinatorStage::Idle);
    }

    #[test]
    fn rapid_debounce_drops_bounce_presses_but_keeps_external_triggers() {
        let mut s = CoordinatorState::new();
        let t0 = Instant::now();
        assert!(s
            .on_input(CoordinatorInput::TogglePress {
                received_at: t0,
                external: false
            })
            .is_some());
        s.on_start_outcome(Some(1), TriggerMode::Toggle);

        assert!(s
            .on_input(CoordinatorInput::TogglePress {
                received_at: t0 + ms(10),
                external: false
            })
            .is_none());
        assert_eq!(
            s.on_input(CoordinatorInput::TogglePress {
                received_at: t0 + ms(10),
                external: true
            }),
            Some(CoordinatorEffect::Stop {
                op_id: 1,
                auto_polish: true
            })
        );
    }

    #[test]
    fn reset_to_idle_clears_stage_grace_and_pending_start() {
        let mut s = CoordinatorState::new();
        let t0 = Instant::now();
        s.on_input(CoordinatorInput::HoldDown {
            received_at: t0,
            external: true,
        });
        s.on_start_outcome(Some(42), TriggerMode::Hold);
        s.on_input(CoordinatorInput::HoldUp {
            received_at: t0 + ms(200),
        });
        assert!(s.grace_deadline().is_some());

        s.reset_to_idle();
        assert_eq!(s.stage, CoordinatorStage::Idle);
        assert!(s.grace_deadline().is_none());
        assert_eq!(
            s.on_input(CoordinatorInput::TogglePress {
                received_at: t0 + ms(300),
                external: true
            }),
            Some(CoordinatorEffect::Start {
                trigger: TriggerMode::Toggle,
                report_error_toast: true
            })
        );
    }
}
