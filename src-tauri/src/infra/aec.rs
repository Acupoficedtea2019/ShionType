use std::collections::VecDeque;
use std::sync::Mutex;

pub const AEC_SAMPLE_RATE: usize = 16_000;
const FRAME_LEN: usize = 256; // 16 ms @ 16 kHz
const SUBBLOCK_LEN: usize = 64; // 4 ms envelope resolution
const MAX_REF_BUFFER_SAMPLES: usize = 24_000; // 1.5 s cap (pure in-memory)
const MAX_DELAY_SAMPLES: usize = 4_000; // 250 ms speaker-to-mic acoustic delay search
const DELAY_STEP_SAMPLES: usize = 128; // 8 ms coarse lag grid
const FILTER_LEN: usize = 384; // 24 ms FIR room tail
const REF_HISTORY_CAP: usize = MAX_DELAY_SAMPLES + FILTER_LEN + FRAME_LEN * 8;
const REF_ACTIVE_RMS: f32 = 0.0025;
const REF_GATE_RMS: f32 = 0.004;
const EPS: f32 = 1e-6;

/// Returns true for virtual loopback / stereo-mix capture devices that record system output.
pub fn is_loopback_or_stereo_mix_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("blackhole")
        || lower.contains("loopback")
        || lower.contains("soundflower")
        || lower.contains("stereo mix")
        || name.contains("立体声混音")
        || lower.contains("what u hear")
        || name.contains("您听到的声音")
        || lower.contains("cable output")
        || lower.contains("vb-audio")
        || lower.contains("voicemeeter out")
        || (lower.contains("aggregate") && lower.contains("shion"))
}

fn extract_hardware_tag(name: &str) -> Option<String> {
    let start = name.rfind('(')?;
    let end = name.rfind(')')?;
    if end <= start + 1 {
        return None;
    }
    let tag = name[start + 1..end].trim().to_ascii_lowercase();
    (!tag.is_empty()).then_some(tag)
}

/// Detects mics embedded inside speaker/soundbar hardware where speaker bleed is severe.
pub fn is_speaker_integrated_mic_name(mic_name: &str, default_output_name: Option<&str>) -> bool {
    let lower = mic_name.to_ascii_lowercase();
    if mic_name.contains("电脑音箱")
        || lower.contains("soundbar")
        || lower.contains("speakerphone")
    {
        return true;
    }
    if let Some(out_name) = default_output_name {
        let out_lower = out_name.to_ascii_lowercase();
        let out_is_speaker = out_name.contains("音箱")
            || out_lower.contains("speaker")
            || out_lower.contains("soundbar");
        if out_is_speaker {
            if let (Some(mic_tag), Some(out_tag)) =
                (extract_hardware_tag(mic_name), extract_hardware_tag(out_name))
            {
                if mic_tag == out_tag {
                    return true;
                }
            }
        }
    }
    false
}

/// Smart auto-microphone selector:
/// 1. Keep system default if it is neither loopback nor speaker-integrated.
/// 2. Otherwise prefer the first dedicated microphone (neither loopback nor speaker-integrated).
/// 3. Fallback to first non-loopback device, then default / index 0.
pub fn choose_auto_microphone_index(
    input_names: &[String],
    default_input_name: Option<&str>,
    default_output_name: Option<&str>,
) -> Option<usize> {
    if input_names.is_empty() {
        return None;
    }
    let default_idx = default_input_name
        .and_then(|def| input_names.iter().position(|n| n.as_str() == def));

    if let Some(idx) = default_idx {
        let name = &input_names[idx];
        if !is_loopback_or_stereo_mix_name(name)
            && !is_speaker_integrated_mic_name(name, default_output_name)
        {
            return Some(idx);
        }
    }

    if let Some(idx) = input_names.iter().position(|n| {
        !is_loopback_or_stereo_mix_name(n)
            && !is_speaker_integrated_mic_name(n, default_output_name)
    }) {
        return Some(idx);
    }

    if let Some(idx) = input_names
        .iter()
        .position(|n| !is_loopback_or_stereo_mix_name(n))
    {
        return Some(idx);
    }

    default_idx.or(Some(0))
}

/// Lock-light in-memory ring buffer fed by system playback loopback (never persisted to disk).
pub struct LoopbackRefBuffer {
    samples: Mutex<VecDeque<f32>>,
}

impl Default for LoopbackRefBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl LoopbackRefBuffer {
    pub fn new() -> Self {
        Self {
            samples: Mutex::new(VecDeque::with_capacity(8_192)),
        }
    }

    pub fn push_chunk(&self, chunk: &[f32]) {
        if chunk.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.samples.try_lock() {
            let overflow = (guard.len() + chunk.len()).saturating_sub(MAX_REF_BUFFER_SAMPLES);
            for _ in 0..overflow {
                let _ = guard.pop_front();
            }
            guard.extend(chunk.iter().copied());
        }
    }

    pub fn drain_into(&self, dst: &mut VecDeque<f32>, cap: usize) {
        if let Ok(mut guard) = self.samples.try_lock() {
            if guard.is_empty() {
                return;
            }
            let overflow = (dst.len() + guard.len()).saturating_sub(cap);
            for _ in 0..overflow {
                let _ = dst.pop_front();
            }
            dst.extend(guard.drain(..));
        }
    }
}

/// Real-time 16 kHz mono system-reference NLMS echo canceller + coherence residual suppressor.
pub struct SystemReferenceAec {
    ref_buf: std::sync::Arc<LoopbackRefBuffer>,
    ref_history: VecDeque<f32>,
    mic_pending: Vec<f32>,
    mic_history: Vec<f32>,
    weights: Vec<f32>,
    tracked_delay: usize,
    bleed_ratio: f32,
    gain_smooth: f32,
    double_talk_hangover: usize,
    frames_processed: usize,
}

impl SystemReferenceAec {
    pub fn new(ref_buf: std::sync::Arc<LoopbackRefBuffer>) -> Self {
        Self {
            ref_buf,
            ref_history: VecDeque::with_capacity(REF_HISTORY_CAP),
            mic_pending: Vec::with_capacity(FRAME_LEN * 2),
            mic_history: Vec::with_capacity(MAX_DELAY_SAMPLES + FRAME_LEN),
            weights: vec![0.0_f32; FILTER_LEN],
            tracked_delay: 0,
            bleed_ratio: 0.35,
            gain_smooth: 1.0,
            double_talk_hangover: 0,
            frames_processed: 0,
        }
    }

    pub fn process_chunk(&mut self, mic_16k: &[f32]) -> Vec<f32> {
        if mic_16k.is_empty() {
            return Vec::new();
        }
        self.ref_buf
            .drain_into(&mut self.ref_history, REF_HISTORY_CAP);
        self.mic_pending.extend_from_slice(mic_16k);

        let mut out = Vec::with_capacity(mic_16k.len());
        while self.mic_pending.len() >= FRAME_LEN {
            let frame: [f32; FRAME_LEN] = self.mic_pending[..FRAME_LEN]
                .try_into()
                .expect("checked len >= FRAME_LEN");
            self.mic_pending.drain(..FRAME_LEN);
            let cleaned = self.process_frame(&frame);
            out.extend_from_slice(&cleaned);
        }
        out
    }

    pub fn flush(&mut self) -> Vec<f32> {
        if self.mic_pending.is_empty() {
            return Vec::new();
        }
        self.ref_buf
            .drain_into(&mut self.ref_history, REF_HISTORY_CAP);
        let ref_rms = self.recent_ref_rms(FRAME_LEN * 4);
        if ref_rms < REF_ACTIVE_RMS {
            return std::mem::take(&mut self.mic_pending);
        }
        let gain = self.gain_smooth;
        self.mic_pending
            .drain(..)
            .map(|s| (s * gain).clamp(-1.0, 1.0))
            .collect()
    }

    fn recent_ref_rms(&self, window: usize) -> f32 {
        let len = self.ref_history.len();
        if len == 0 {
            return 0.0;
        }
        let take = len.min(window);
        let start = len - take;
        let sq: f32 = self.ref_history.iter().skip(start).map(|s| s * s).sum();
        (sq / take as f32).sqrt()
    }

    fn ref_sample_from_end(&self, lag_from_end: usize) -> f32 {
        let len = self.ref_history.len();
        if lag_from_end >= len {
            0.0
        } else {
            self.ref_history[len - 1 - lag_from_end]
        }
    }

    fn estimate_delay_coarse(&self) -> Option<(usize, f32)> {
        let mic_len = self.mic_history.len();
        let ref_len = self.ref_history.len();
        let corr_len = 1024usize.min(mic_len);
        if corr_len < FRAME_LEN * 2 || ref_len < corr_len + 256 {
            return None;
        }
        let num_blocks = corr_len / SUBBLOCK_LEN;
        let mut mic_env = vec![0.0_f32; num_blocks];
        let mic_start = mic_len - num_blocks * SUBBLOCK_LEN;
        for b in 0..num_blocks {
            let s = mic_start + b * SUBBLOCK_LEN;
            let e: f32 = self.mic_history[s..s + SUBBLOCK_LEN]
                .iter()
                .map(|x| x.abs())
                .sum();
            mic_env[b] = e;
        }
        let mic_mean = mic_env.iter().sum::<f32>() / num_blocks as f32;
        let mic_norm: f32 = mic_env
            .iter()
            .map(|&v| {
                let d = v - mic_mean;
                d * d
            })
            .sum::<f32>()
            .sqrt();
        if mic_norm < EPS {
            return None;
        }

        let max_lag = MAX_DELAY_SAMPLES.min(ref_len.saturating_sub(num_blocks * SUBBLOCK_LEN));
        let mut best_lag = self.tracked_delay;
        let mut best_corr = -1.0_f32;

        let mut lag = 0usize;
        while lag <= max_lag {
            let mut dot = 0.0_f32;
            let mut ref_sum = 0.0_f32;
            let mut ref_sq = 0.0_f32;
            let mut ref_env = vec![0.0_f32; num_blocks];
            let base = ref_len - lag - num_blocks * SUBBLOCK_LEN;
            for b in 0..num_blocks {
                let s = base + b * SUBBLOCK_LEN;
                let mut e = 0.0_f32;
                for i in 0..SUBBLOCK_LEN {
                    e += self.ref_history[s + i].abs();
                }
                ref_env[b] = e;
                ref_sum += e;
            }
            let ref_mean = ref_sum / num_blocks as f32;
            for b in 0..num_blocks {
                let dr = ref_env[b] - ref_mean;
                let dm = mic_env[b] - mic_mean;
                dot += dr * dm;
                ref_sq += dr * dr;
            }
            let ref_norm = ref_sq.sqrt();
            if ref_norm > EPS {
                let corr = dot / (mic_norm * ref_norm);
                if corr > best_corr {
                    best_corr = corr;
                    best_lag = lag;
                }
            }
            lag += DELAY_STEP_SAMPLES;
        }

        (best_corr > 0.28).then_some((best_lag, best_corr))
    }

    fn process_frame(&mut self, mic_frame: &[f32; FRAME_LEN]) -> [f32; FRAME_LEN] {
        self.frames_processed += 1;

        self.mic_history.extend_from_slice(mic_frame);
        let mic_cap = MAX_DELAY_SAMPLES + FRAME_LEN * 4;
        if self.mic_history.len() > mic_cap {
            let drop_n = self.mic_history.len() - mic_cap;
            self.mic_history.drain(..drop_n);
        }

        // Fast bit-exact passthrough when no system audio is playing.
        let ref_recent_rms = self.recent_ref_rms(MAX_DELAY_SAMPLES.min(self.ref_history.len()));
        if ref_recent_rms < REF_ACTIVE_RMS {
            self.gain_smooth = 1.0;
            self.double_talk_hangover = 0;
            for w in &mut self.weights {
                *w *= 0.995;
            }
            return *mic_frame;
        }

        // Periodically track speaker-to-mic acoustic delay.
        if self.frames_processed % 4 == 1 && ref_recent_rms >= REF_GATE_RMS {
            if let Some((est_delay, corr)) = self.estimate_delay_coarse() {
                let diff = est_delay.abs_diff(self.tracked_delay);
                if diff > DELAY_STEP_SAMPLES && corr > 0.36 {
                    self.tracked_delay = est_delay;
                }
            }
        }

        // Compute frame RMS for mic and delayed reference window.
        let ref_len = self.ref_history.len();
        let delay = self.tracked_delay.min(ref_len.saturating_sub(FRAME_LEN));
        let mut mic_sq = 0.0_f32;
        let mut ref_sq = 0.0_f32;
        for i in 0..FRAME_LEN {
            let m = mic_frame[i];
            let r = self.ref_sample_from_end(delay + (FRAME_LEN - 1 - i));
            mic_sq += m * m;
            ref_sq += r * r;
        }
        let mic_rms = (mic_sq / FRAME_LEN as f32).sqrt();
        let ref_rms = (ref_sq / FRAME_LEN as f32).sqrt();

        // Double-talk detector: near-end speech exceeds tracked speaker bleed envelope.
        let expected_bleed = self.bleed_ratio * ref_rms;
        let is_double_talk =
            mic_rms > (expected_bleed * 1.65).max(0.018) && mic_rms > ref_rms * 0.25;
        if is_double_talk {
            self.double_talk_hangover = 3; // 48 ms
        } else if self.double_talk_hangover > 0 {
            self.double_talk_hangover -= 1;
        }

        // NLMS adaptive FIR echo subtraction around tracked delay.
        let mu = if is_double_talk || self.double_talk_hangover > 0 {
            0.02_f32
        } else {
            0.22_f32
        };

        let mut residual = [0.0_f32; FRAME_LEN];
        let mut pred_sq = 0.0_f32;
        let mut res_sq = 0.0_f32;
        let mut cross_dot = 0.0_f32;
        let mut res_ref_dot = 0.0_f32;

        for i in 0..FRAME_LEN {
            let base_lag = delay + (FRAME_LEN - 1 - i);
            let mut y_hat = 0.0_f32;
            let mut x_energy = 1e-4_f32;
            for k in 0..FILTER_LEN {
                let x = self.ref_sample_from_end(base_lag + k);
                y_hat += self.weights[k] * x;
                x_energy += x * x;
            }
            let e = mic_frame[i] - y_hat;
            let step = mu * e / x_energy;
            if ref_rms >= REF_GATE_RMS {
                for k in 0..FILTER_LEN {
                    let x = self.ref_sample_from_end(base_lag + k);
                    self.weights[k] = (self.weights[k] + step * x).clamp(-1.5, 1.5);
                }
            }
            let r0 = self.ref_sample_from_end(base_lag);
            cross_dot += mic_frame[i] * r0;
            res_ref_dot += e * r0;
            pred_sq += y_hat * y_hat;
            res_sq += e * e;
            residual[i] = e;
        }

        let pred_rms = (pred_sq / FRAME_LEN as f32).sqrt();
        let residual_rms = (res_sq / FRAME_LEN as f32).sqrt();
        let coh_raw = if mic_sq > EPS && ref_sq > EPS {
            (cross_dot / (mic_sq.sqrt() * ref_sq.sqrt())).abs()
        } else {
            0.0
        };
        let coh_res = if res_sq > EPS && ref_sq > EPS {
            (res_ref_dot / (res_sq.sqrt() * ref_sq.sqrt())).abs()
        } else {
            0.0
        };
        let coh = coh_raw.max(coh_res);

        // Update speaker-to-mic bleed ratio conservatively only during far-end-only frames.
        if ref_rms >= REF_GATE_RMS && !is_double_talk {
            let ratio_inst = (mic_rms / ref_rms.max(EPS)).clamp(0.02, 2.5);
            self.bleed_ratio = self.bleed_ratio * 0.90 + ratio_inst * 0.10;
        }

        let active_ref = ref_rms >= REF_GATE_RMS;
        let far_end_dominated = active_ref
            && ((mic_rms <= (self.bleed_ratio * ref_rms * 1.55).max(0.014))
                || (coh >= 0.52 && residual_rms <= (pred_rms.max(expected_bleed) * 1.6)));

        let target_gain = if !far_end_dominated || self.double_talk_hangover > 0 {
            1.0_f32
        } else {
            0.025_f32 // -32 dB residual suppression
        };

        let alpha = if target_gain > self.gain_smooth {
            0.75_f32 // fast attack to never clip near-end consonants
        } else {
            0.35_f32
        };
        self.gain_smooth = self.gain_smooth + (target_gain - self.gain_smooth) * alpha;

        let mut out = [0.0_f32; FRAME_LEN];
        for i in 0..FRAME_LEN {
            out[i] = (residual[i] * self.gain_smooth).clamp(-1.0, 1.0);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn quiet_reference_is_bit_exact_passthrough() {
        let ref_buf = Arc::new(LoopbackRefBuffer::new());
        let mut aec = SystemReferenceAec::new(Arc::clone(&ref_buf));
        let mic: Vec<f32> = (0..1024)
            .map(|i| 0.2 * ((i as f32 * 0.09).sin()))
            .collect();
        let out = aec.process_chunk(&mic);
        assert_eq!(out, mic);
    }

    #[test]
    fn pure_streaming_video_bleed_is_suppressed_by_over_25db() {
        let ref_buf = Arc::new(LoopbackRefBuffer::new());
        let mut aec = SystemReferenceAec::new(Arc::clone(&ref_buf));

        // 2 seconds of speech-like modulated reference audio (far-end streaming video).
        let n = 32_000usize;
        let delay = 512usize; // 32 ms speaker-to-mic acoustic path
        let ref_sig: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / AEC_SAMPLE_RATE as f32;
                let env = 0.5 + 0.5 * (t * 4.5 * std::f32::consts::TAU).sin();
                let carrier = 0.45 * (t * 210.0 * std::f32::consts::TAU).sin()
                    + 0.35 * (t * 480.0 * std::f32::consts::TAU).sin()
                    + 0.2 * (t * 930.0 * std::f32::consts::TAU).sin();
                0.35 * env * carrier
            })
            .collect();

        // Pure delayed & attenuated echo reaching the microphone (no user talking).
        let mut mic_sig = vec![0.0_f32; n];
        for i in (delay + 3)..n {
            mic_sig[i] = 0.42 * ref_sig[i - delay] + 0.08 * ref_sig[i - delay - 3];
        }

        let mut outputs = Vec::with_capacity(n);
        for start in (0..n).step_by(FRAME_LEN) {
            let end = (start + FRAME_LEN).min(n);
            ref_buf.push_chunk(&ref_sig[start..end]);
            outputs.extend(aec.process_chunk(&mic_sig[start..end]));
        }

        let tail_in = &mic_sig[n / 2..];
        let tail_out = &outputs[n / 2..];
        let ratio = rms(tail_out) / rms(tail_in).max(1e-6);
        assert!(
            ratio < 0.10,
            "expected >90% RMS attenuation on pure streaming echo, got ratio={ratio:.4}"
        );
    }

    #[test]
    fn double_talk_preserves_near_end_user_speech() {
        let ref_buf = Arc::new(LoopbackRefBuffer::new());
        let mut aec = SystemReferenceAec::new(Arc::clone(&ref_buf));

        let n = 24_000usize;
        let delay = 256usize;
        let ref_sig: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / AEC_SAMPLE_RATE as f32;
                0.15 * (t * 320.0 * std::f32::consts::TAU).sin()
            })
            .collect();
        let near_sig: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / AEC_SAMPLE_RATE as f32;
                if i >= n / 2 {
                    0.35 * (t * 670.0 * std::f32::consts::TAU).sin()
                } else {
                    0.0
                }
            })
            .collect();

        let mut mic_sig = vec![0.0_f32; n];
        for i in 0..n {
            let echo = if i >= delay {
                0.30 * ref_sig[i - delay]
            } else {
                0.0
            };
            mic_sig[i] = echo + near_sig[i];
        }

        let mut outputs = Vec::with_capacity(n);
        for start in (0..n).step_by(FRAME_LEN) {
            let end = (start + FRAME_LEN).min(n);
            ref_buf.push_chunk(&ref_sig[start..end]);
            outputs.extend(aec.process_chunk(&mic_sig[start..end]));
        }

        let near_tail = &near_sig[n / 2 + 1024..];
        let out_tail = &outputs[n / 2 + 1024..];
        let preserved = rms(out_tail) / rms(near_tail).max(1e-6);
        assert!(
            preserved > 0.70,
            "expected >70% near-end voice preserved during double-talk, got {preserved:.4}"
        );
    }

    #[test]
    fn auto_mic_selector_skips_loopback_and_soundbar_mic() {
        let inputs = vec![
            "立体声混音 (Realtek)".to_string(),
            "麦克风 (Redmi 电脑音箱)".to_string(),
            "麦克风 (PD200X Podcast Microphone)".to_string(),
        ];
        let chosen = choose_auto_microphone_index(
            &inputs,
            Some("麦克风 (Redmi 电脑音箱)"),
            Some("扬声器 (Redmi 电脑音箱)"),
        );
        assert_eq!(chosen, Some(2));

        assert!(is_loopback_or_stereo_mix_name("Stereo Mix (Realtek)"));
        assert!(is_loopback_or_stereo_mix_name("BlackHole 2ch"));
        assert!(is_speaker_integrated_mic_name(
            "麦克风 (MyDesk Speaker)",
            Some("扬声器 (MyDesk Speaker)")
        ));
    }
}
