pub use crate::infra::audio_capture::{list_input_devices, AudioDeviceInfo, AudioStopResult};
use crate::infra::audio_capture::{AudioCapture, CaptureSource};
use std::sync::mpsc::Sender;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

pub struct AudioRecorder {
    app: AppHandle,
    capture: AudioCapture,
}

impl AudioRecorder {
    pub fn start(
        app: AppHandle,
        preferred_mic: Option<String>,
        chunk_tx: Option<Sender<Vec<f32>>>,
    ) -> Result<Self, String> {
        let app_poll = app.clone();
        let capture = AudioCapture::spawn(
            CaptureSource::Microphone {
                preferred: preferred_mic,
            },
            Duration::from_millis(50),
            Duration::from_secs(6),
            move |chunk| {
                if let Some(ref tx) = chunk_tx {
                    let _ = tx.send(chunk);
                }
            },
            move |level, _| {
                let _ = app_poll.emit("audio-level", level);
            },
        )?;

        Ok(Self { app, capture })
    }

    pub fn stop(self) -> AudioStopResult {
        let result = self.capture.stop();
        let _ = self.app.emit("audio-level", 0.0_f32);
        result
    }
}
