pub use crate::infra::audio_capture::{list_input_devices, AudioDeviceInfo, AudioStopResult};
use crate::infra::audio_capture::{AudioCapture, CaptureSource};
use std::sync::mpsc::Sender;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

pub struct AudioRecorder {
    app: AppHandle,
    capture: AudioCapture,
}

impl AudioRecorder {
    pub fn start(
        app: AppHandle,
        preferred_mic: Option<String>,
        echo_cancel: bool,
        chunk_tx: Option<Sender<Vec<f32>>>,
    ) -> Result<Self, String> {
        let app_poll = app.clone();
        let mut main_tick: u32 = 0;
        let capture = AudioCapture::spawn(
            CaptureSource::Microphone {
                preferred: preferred_mic,
                echo_cancel,
            },
            Duration::from_millis(16),
            Duration::from_secs(6),
            move |chunk| {
                if let Some(ref tx) = chunk_tx {
                    let _ = tx.send(chunk);
                }
            },
            move |level, _| {
                let _ = app_poll.emit_to("overlay", "audio-level", level);
                main_tick = main_tick.wrapping_add(1);
                if main_tick % 4 == 0
                    && app_poll
                        .get_webview_window("main")
                        .is_some_and(|w| w.is_visible().unwrap_or(false))
                {
                    let _ = app_poll.emit_to("main", "audio-level", level);
                }
            },
        )?;

        Ok(Self { app, capture })
    }

    pub fn stop(self) -> AudioStopResult {
        let result = self.capture.stop();
        let _ = self.app.emit_to("overlay", "audio-level", 0.0_f32);
        let _ = self.app.emit_to("main", "audio-level", 0.0_f32);
        result
    }

    pub fn abort(self) -> AudioStopResult {
        let result = self.capture.abort();
        let _ = self.app.emit_to("overlay", "audio-level", 0.0_f32);
        let _ = self.app.emit_to("main", "audio-level", 0.0_f32);
        result
    }
}
