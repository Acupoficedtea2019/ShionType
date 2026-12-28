use crate::domain::PunctuationStyle;
use crate::services::voice_operation::{run_cancellable, VoiceOperationToken};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub type OnChunkPolished = Arc<dyn Fn(String, usize) + Send + Sync>;

#[derive(Debug, Clone, Default)]
pub struct LivePolishState {
    pub consumed_seg_count: usize,
    pub consumed_raw_segments: Vec<String>,
    pub polished_chunks: Vec<String>,
    pub total_llm_ms: u64,
    pub model_used: String,
    pub had_fallback: bool,
    pub adopted_in_flight: bool,
    pub reclean_chars: usize,
    pub diag_notes: Vec<String>,
}

impl LivePolishState {
    pub fn matches_pass2_prefix(&self, pass2_segments: &[String]) -> bool {
        if self.consumed_seg_count == 0
            || self.consumed_seg_count > pass2_segments.len()
            || self.consumed_raw_segments.len() != self.consumed_seg_count
        {
            return false;
        }
        self.consumed_raw_segments
            .iter()
            .zip(pass2_segments.iter())
            .all(|(seen, actual)| seen.trim() == actual.trim())
    }
}

#[derive(Debug, Clone)]
pub enum LivePolishChunkResult {
    EmptyOrFiller {
        diag_notes: Vec<String>,
    },
    Completed {
        cleaned_text: String,
        duration_ms: u64,
        model_used: String,
        local_fallback_notice: Option<String>,
        diag_notes: Vec<String>,
    },
    Failed {
        error: String,
        diag_notes: Vec<String>,
    },
}

const TAIL_RECLEAN_CORRECTION_MARKERS: &[&str] = &["不对", "不是", "改为", "重来", "算了"];

fn has_tail_reclean_correction_marker(text: &str) -> bool {
    TAIL_RECLEAN_CORRECTION_MARKERS
        .iter()
        .any(|m| text.contains(m))
        || crate::fact_guard::has_self_correction_marker(text)
}

fn ends_with_chunk_sentence_punct(text: &str) -> bool {
    let trimmed = text.trim_end_matches(|c: char| matches!(c, ' ' | '\t' | '\r'));
    trimmed
        .chars()
        .last()
        .is_some_and(|ch| matches!(ch, '。' | '！' | '？' | '!' | '?' | '.' | '\n'))
}

fn is_sentence_terminator_at(text: &str, byte_idx: usize, ch: char) -> bool {
    match ch {
        '。' | '！' | '？' | '!' | '?' | '\n' => true,
        '.' => {
            let after = &text[byte_idx + ch.len_utf8()..];
            let followed_by_boundary = after.is_empty()
                || after
                    .chars()
                    .next()
                    .is_some_and(|next| next.is_whitespace());
            if !followed_by_boundary {
                return false;
            }
            // Avoid splitting numbered list markers like "1. " or "12. " at start of line.
            let before = &text[..byte_idx];
            let line_before = before.rsplit('\n').next().unwrap_or(before).trim_start();
            let is_list_num =
                !line_before.is_empty() && line_before.chars().all(|c| c.is_ascii_digit());
            !is_list_num
        }
        _ => false,
    }
}

fn split_last_sentence(text: &str) -> (&str, &str) {
    let trimmed = text.trim_end_matches(|c: char| matches!(c, ' ' | '\t' | '\r'));
    if trimmed.is_empty() {
        return ("", "");
    }
    let mut search_end = trimmed.len();
    for (idx, ch) in trimmed.char_indices().rev() {
        if matches!(ch, '。' | '！' | '？' | '!' | '?' | '\n' | '.')
            && is_sentence_terminator_at(trimmed, idx, ch)
        {
            search_end = idx;
        } else if !ch.is_whitespace() {
            break;
        }
    }
    let searchable = &trimmed[..search_end];
    let mut split_at: Option<usize> = None;
    for (idx, ch) in searchable.char_indices().rev() {
        if is_sentence_terminator_at(trimmed, idx, ch) {
            let end = idx + ch.len_utf8();
            if !trimmed[end..].trim().is_empty() {
                split_at = Some(end);
                break;
            }
        }
    }
    match split_at {
        Some(pos) => (trimmed[..pos].trim_end(), trimmed[pos..].trim_start()),
        None => ("", trimmed.trim_start()),
    }
}

/// Decides whether accumulated hold-to-talk segments should be dispatched to the LLM now.
pub fn should_flush_batch(pending: &[(usize, String)], release_signaled: bool) -> bool {
    let pending_chars: usize = pending.iter().map(|(_, s)| s.trim().chars().count()).sum();
    if pending_chars == 0 {
        return false;
    }
    if release_signaled {
        return true;
    }
    let non_empty_count = pending.iter().filter(|(_, s)| !s.trim().is_empty()).count();
    let last_ends_sentence = pending
        .iter()
        .rev()
        .map(|(_, s)| s.trim_end())
        .find(|s| !s.is_empty())
        .and_then(|s| s.chars().last())
        .is_some_and(|ch| matches!(ch, '。' | '！' | '？' | '!' | '?'));
    (pending_chars >= 22 && last_ends_sentence)
        || pending_chars >= 32
        || (non_empty_count >= 2 && pending_chars >= 20)
}

/// Pops only the last sentence from the previous pre-polished chunk when the incoming tail
/// either continues a mid-sentence boundary or contains a self-correction marker.
pub fn extract_reclean_boundary(
    polished_chunks: &mut Vec<String>,
    tail_raw: &str,
) -> (String, usize) {
    let tail_trimmed = tail_raw.trim();
    if tail_trimmed.is_empty() {
        return (tail_raw.to_string(), 0);
    }
    while polished_chunks
        .last()
        .is_some_and(|chunk| chunk.trim().is_empty())
    {
        polished_chunks.pop();
    }
    let Some(last_chunk) = polished_chunks.last() else {
        return (tail_raw.to_string(), 0);
    };

    let needs_reclean = !ends_with_chunk_sentence_punct(last_chunk)
        || has_tail_reclean_correction_marker(tail_trimmed);
    if !needs_reclean {
        return (tail_raw.to_string(), 0);
    }

    let popped = {
        let last_mut = polished_chunks.last_mut().expect("checked non-empty");
        let (prefix, last_sent) = split_last_sentence(last_mut);
        let popped_owned = last_sent.trim().to_string();
        if prefix.trim().is_empty() {
            polished_chunks.pop();
        } else {
            *last_mut = prefix.to_string();
        }
        popped_owned
    };

    if popped.is_empty() {
        return (tail_raw.to_string(), 0);
    }

    let popped_chars = popped.chars().count();
    let mut merged = String::with_capacity(popped.len() + tail_trimmed.len() + 1);
    merged.push_str(&popped);
    if popped
        .chars()
        .last()
        .is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '!' | '?'))
        && tail_trimmed
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        merged.push(' ');
    }
    merged.push_str(tail_trimmed);
    (merged, popped_chars)
}

/// Returns `true` only when a self-correction marker appears in earlier committed segments
/// strictly outside the last reclean sentence boundary of `consumed_seg_count`.
pub fn has_cross_chunk_self_correction(
    pass2_segments: &[String],
    consumed_seg_count: usize,
    _tail_raw: &str,
) -> bool {
    let consumed = consumed_seg_count.min(pass2_segments.len());
    if consumed == 0 {
        return false;
    }

    if consumed > 1 {
        let earlier_by_seg = pass2_segments[..consumed - 1]
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !earlier_by_seg.is_empty()
            && crate::fact_guard::has_self_correction_marker(&earlier_by_seg)
        {
            return true;
        }
    }

    let joined_consumed = pass2_segments[..consumed]
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("");
    let (earlier_by_sent, _) = split_last_sentence(&joined_consumed);
    !earlier_by_sent.is_empty()
        && crate::fact_guard::has_self_correction_marker(earlier_by_sent)
}

fn is_alignment_unit(ch: char) -> bool {
    ch.is_alphanumeric()
}

fn count_alignment_units(text: &str) -> usize {
    text.chars().filter(|c| is_alignment_unit(*c)).count()
}

fn slice_after_alignment_units(text: &str, skip_units: usize) -> &str {
    if skip_units == 0 {
        return text;
    }
    let mut seen = 0usize;
    for (idx, ch) in text.char_indices() {
        if is_alignment_unit(ch) {
            seen += 1;
            if seen == skip_units {
                let next_pos = idx + ch.len_utf8();
                return text[next_pos..].trim_start_matches(|c: char| {
                    c.is_whitespace() || matches!(c, '，' | ',' | '。' | '、' | '；' | ';')
                });
            }
        }
    }
    ""
}

fn append_preview_part(out: &mut String, part: &str) {
    let trimmed = part.trim();
    if trimmed.is_empty() {
        return;
    }
    if !out.is_empty()
        && out.chars().last().is_some_and(|c| c.is_ascii_alphanumeric())
        && trimmed
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        out.push(' ');
    }
    out.push_str(trimmed);
}

/// Builds the live overlay preview by combining the cleaned polished prefix with any unpolished
/// Pass-2 segments and trailing Pass-1 draft beyond the already-segmented prefix.
pub fn compose_live_overlay_preview(
    polished_prefix: &str,
    consumed_seg_count: usize,
    pipelined_segments: &[String],
    live_draft: &str,
) -> String {
    let prefix = polished_prefix.trim();
    if prefix.is_empty() || consumed_seg_count == 0 {
        return live_draft.to_string();
    }
    let mut out = prefix.to_string();
    let covered_count = consumed_seg_count.min(pipelined_segments.len());
    if covered_count < pipelined_segments.len() {
        for seg in &pipelined_segments[covered_count..] {
            append_preview_part(&mut out, seg);
        }
    }
    let all_seg_units: usize = pipelined_segments
        .iter()
        .map(|s| count_alignment_units(s))
        .sum();
    let draft_tail = slice_after_alignment_units(live_draft, all_seg_units);
    append_preview_part(&mut out, draft_tail);
    out
}

/// Composes the overlay preview and applies stateless pure-code self-repair/disfluency cleanup
/// strictly for display (`rt.partial_text`), never mutating raw segments or `typed_in_dialog`.
pub fn compose_live_overlay_preview_with_hl(
    polished_prefix: &str,
    consumed_seg_count: usize,
    pipelined_segments: &[String],
    live_draft: &str,
    app_context: Option<&str>,
    user_hotwords: &[String],
    memory: Option<&crate::personal_memory::PersonalMemoryStore>,
) -> String {
    let composed = compose_live_overlay_preview(
        polished_prefix,
        consumed_seg_count,
        pipelined_segments,
        live_draft,
    );
    crate::correction::CorrectionEngine::preview_streaming_draft(
        &composed,
        app_context,
        user_hotwords,
        memory,
    )
}

fn record_seen_raw(seen_raw: &mut Vec<String>, idx: usize, seg_text: &str) {
    if seen_raw.len() <= idx {
        seen_raw.resize(idx + 1, String::new());
    }
    seen_raw[idx] = seg_text.to_string();
}

/// Runtime-agnostic live-polish loop that batches segments during hold-to-talk, gracefully drains
/// in-flight/pending work after key release, and cancels immediately on `VoiceOperationToken`.
pub async fn run_live_polish_loop<F, Fut>(
    token: VoiceOperationToken,
    release_signaled: Arc<AtomicBool>,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<(usize, String)>,
    punctuation_style: PunctuationStyle,
    initial_prev_ctx: Option<String>,
    on_chunk_polished: Option<OnChunkPolished>,
    mut polish_fn: F,
) -> LivePolishState
where
    F: FnMut(String, Option<String>) -> Fut,
    Fut: Future<Output = LivePolishChunkResult>,
{
    let mut state = LivePolishState::default();
    let mut pending: Vec<(usize, String)> = Vec::new();
    let mut seen_raw: Vec<String> = Vec::new();

    while !token.is_cancelled() {
        let Some(msg_opt) = run_cancellable(token.cancel_receiver(), rx.recv()).await else {
            break;
        };

        let mut channel_closed = false;
        match msg_opt {
            Some((idx, seg_text)) => {
                record_seen_raw(&mut seen_raw, idx, &seg_text);
                if !seg_text.trim().is_empty() {
                    pending.push((idx, seg_text));
                }
                while let Ok((more_idx, more_text)) = rx.try_recv() {
                    record_seen_raw(&mut seen_raw, more_idx, &more_text);
                    if !more_text.trim().is_empty() {
                        pending.push((more_idx, more_text));
                    }
                }
            }
            None => {
                channel_closed = true;
            }
        }

        let released_now = release_signaled.load(Ordering::Acquire);
        let should_flush = if channel_closed {
            released_now && should_flush_batch(&pending, true)
        } else {
            should_flush_batch(&pending, released_now)
        };

        if !should_flush {
            if channel_closed {
                break;
            }
            continue;
        }

        let started_after_release = released_now;
        let Some(last_idx) = pending.last().map(|(i, _)| *i) else {
            if channel_closed {
                break;
            }
            continue;
        };
        let batch_raw = pending
            .iter()
            .map(|(_, s)| s.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        pending.clear();

        if batch_raw.is_empty() {
            state.consumed_seg_count = last_idx + 1;
            state.consumed_raw_segments =
                seen_raw[..state.consumed_seg_count.min(seen_raw.len())].to_vec();
            if channel_closed {
                break;
            }
            continue;
        }

        let (effective_raw, recleaned) =
            if !state.polished_chunks.is_empty() && !crate::llm::is_pure_filler(&batch_raw) {
                extract_reclean_boundary(&mut state.polished_chunks, &batch_raw)
            } else {
                (batch_raw, 0)
            };
        let batch_has_content =
            !crate::domain::deterministic_clean_dictation(&effective_raw).is_empty();
        let chunk_prev_ctx = state
            .polished_chunks
            .last()
            .map(|s| trailing_chars(s, 80))
            .or_else(|| initial_prev_ctx.clone());

        let Some(outcome) = run_cancellable(
            token.cancel_receiver(),
            polish_fn(effective_raw, chunk_prev_ctx),
        )
        .await
        else {
            break;
        };

        let finished_after_release = release_signaled.load(Ordering::Acquire);
        match outcome {
            LivePolishChunkResult::EmptyOrFiller { diag_notes } => {
                state.diag_notes.extend(diag_notes);
                if batch_has_content {
                    state.had_fallback = true;
                    break;
                }
                state.reclean_chars = state.reclean_chars.saturating_add(recleaned);
                state.consumed_seg_count = last_idx + 1;
                state.consumed_raw_segments =
                    seen_raw[..state.consumed_seg_count.min(seen_raw.len())].to_vec();
                if started_after_release || finished_after_release {
                    state.adopted_in_flight = true;
                }
            }
            LivePolishChunkResult::Completed {
                cleaned_text,
                duration_ms,
                model_used,
                local_fallback_notice,
                diag_notes,
            } => {
                state.diag_notes.extend(diag_notes);
                if local_fallback_notice.is_some()
                    || (cleaned_text.trim().is_empty() && batch_has_content)
                {
                    state.had_fallback = true;
                    break;
                }
                state.reclean_chars = state.reclean_chars.saturating_add(recleaned);
                state.consumed_seg_count = last_idx + 1;
                state.consumed_raw_segments =
                    seen_raw[..state.consumed_seg_count.min(seen_raw.len())].to_vec();
                if !cleaned_text.trim().is_empty() {
                    state.polished_chunks.push(cleaned_text);
                }
                state.total_llm_ms = state.total_llm_ms.saturating_add(duration_ms);
                if state.model_used.is_empty() {
                    state.model_used = model_used;
                }
                if started_after_release || finished_after_release {
                    state.adopted_in_flight = true;
                }
                if let Some(ref cb) = on_chunk_polished {
                    if !token.is_cancelled() {
                        let preview =
                            stitch_polished_chunks(&state.polished_chunks, punctuation_style);
                        cb(preview, state.consumed_seg_count);
                    }
                }
            }
            LivePolishChunkResult::Failed { error, diag_notes } => {
                state.diag_notes.extend(diag_notes);
                state
                    .diag_notes
                    .push(format!("[dictation] pre_polish chunk failed: {error}"));
                state.had_fallback = true;
                break;
            }
        }

        if channel_closed {
            break;
        }
    }

    state
}

fn starts_with_list_item(s: &str) -> bool {
    let trimmed = s.trim_start();
    let digit_len = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
    if digit_len > 0 {
        let rest = &trimmed[trimmed
            .char_indices()
            .nth(digit_len)
            .map(|(i, _)| i)
            .unwrap_or(trimmed.len())..];
        if rest.starts_with(". ") || rest.starts_with("、") {
            return true;
        }
    }
    trimmed.starts_with("- ") || trimmed.starts_with("* ")
}

pub(crate) fn stitch_polished_chunks(chunks: &[String], style: PunctuationStyle) -> String {
    let mut out = String::new();
    for raw_chunk in chunks {
        let seg = raw_chunk.trim();
        if seg.is_empty() {
            continue;
        }
        if out.is_empty() {
            out.push_str(seg);
            continue;
        }
        let prev_is_list = out.lines().last().is_some_and(starts_with_list_item);
        let cur_is_list = starts_with_list_item(seg);
        if prev_is_list || cur_is_list || seg.contains('\n') {
            out.push('\n');
        } else if out.chars().last().is_some_and(|c| c.is_ascii_alphanumeric())
            && seg.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        {
            out.push(' ');
        }
        out.push_str(seg);
    }

    let deduped = crate::domain::collapse_repetition_loops(&out);
    match style {
        PunctuationStyle::CasualNoPeriod => crate::llm::strip_trailing_period(&deduped),
        PunctuationStyle::RawNoPunct => crate::llm::strip_all_punctuation(&deduped),
        PunctuationStyle::Smart | PunctuationStyle::CleanOnly => deduped,
    }
}

pub(crate) fn trailing_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    text.chars().skip(count - max_chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::voice_operation::VoiceOperations;
    use std::sync::Mutex;
    use std::time::Duration;
    use tokio::sync::Notify;

    #[test]
    fn should_flush_batch_honors_early_and_release_thresholds() {
        assert!(!should_flush_batch(&[], false));
        assert!(!should_flush_batch(&[], true));
        assert!(!should_flush_batch(&[(0, "   ".to_string())], true));

        let s21_punct = format!("{}。", "你".repeat(20));
        assert_eq!(s21_punct.chars().count(), 21);
        assert!(!should_flush_batch(&[(0, s21_punct)], false));

        let s22_punct = format!("{}。", "你".repeat(21));
        assert_eq!(s22_punct.chars().count(), 22);
        assert!(should_flush_batch(&[(0, s22_punct)], false));
        let s22_exact = format!("{}！", "你".repeat(21));
        assert_eq!(s22_exact.chars().count(), 22);
        assert!(should_flush_batch(&[(0, s22_exact)], false));

        let s22_no_punct = "你".repeat(22);
        assert!(!should_flush_batch(&[(0, s22_no_punct)], false));

        let s31_no_punct = "你".repeat(31);
        assert!(!should_flush_batch(&[(0, s31_no_punct)], false));
        let s32_no_punct = "你".repeat(32);
        assert!(should_flush_batch(&[(0, s32_no_punct)], false));

        let two_19 = vec![(0, "你".repeat(10)), (1, "好".repeat(9))];
        assert!(!should_flush_batch(&two_19, false));
        let two_20 = vec![(0, "你".repeat(10)), (1, "好".repeat(10))];
        assert!(should_flush_batch(&two_20, false));

        let short_tail = vec![(0, "好。".to_string())];
        assert!(!should_flush_batch(&short_tail, false));
        assert!(should_flush_batch(&short_tail, true));
    }

    #[test]
    fn extract_reclean_boundary_handles_mid_sentence_correction_clean_end_and_single_chunk() {
        // Mid-sentence continuation pops only the last sentence.
        let mut chunks = vec!["第一句完成了。第二句还没说完，".to_string()];
        let (merged, reclean_chars) = extract_reclean_boundary(&mut chunks, "继续往下说。");
        assert_eq!(chunks, vec!["第一句完成了。".to_string()]);
        assert_eq!(merged, "第二句还没说完，继续往下说。");
        assert_eq!(reclean_chars, "第二句还没说完，".chars().count());

        // Tail self-correction merges last sentence even after sentence-ending punctuation.
        let mut chunks = vec!["背景说明结束。明天上午开会。".to_string()];
        let (merged, reclean_chars) = extract_reclean_boundary(&mut chunks, "不对，改成下午。");
        assert_eq!(chunks, vec!["背景说明结束。".to_string()]);
        assert_eq!(merged, "明天上午开会。不对，改成下午。");
        assert_eq!(reclean_chars, "明天上午开会。".chars().count());

        // Clean sentence end without correction keeps chunk untouched and returns 0 reclean chars.
        let mut chunks = vec!["第一句完成了。".to_string()];
        let (merged, reclean_chars) = extract_reclean_boundary(&mut chunks, "第二句开始了。");
        assert_eq!(chunks, vec!["第一句完成了。".to_string()]);
        assert_eq!(merged, "第二句开始了。");
        assert_eq!(reclean_chars, 0);

        // Single sentence popped removes chunk entry completely.
        let mut chunks = vec!["We ship version 1.5".to_string()];
        let (merged, reclean_chars) = extract_reclean_boundary(&mut chunks, "tomorrow");
        assert!(chunks.is_empty());
        assert_eq!(merged, "We ship version 1.5 tomorrow");
        assert_eq!(reclean_chars, "We ship version 1.5".chars().count());
    }

    #[test]
    fn has_cross_chunk_self_correction_bails_only_for_earlier_committed_markers() {
        // Earlier committed correction bails out.
        let earlier = vec![
            "我们原本定在周一，说错了，周二。".to_string(),
            "然后讨论发布清单。".to_string(),
            "最后确认测试。".to_string(),
        ];
        assert!(has_cross_chunk_self_correction(
            &earlier,
            2,
            "最后确认测试。"
        ));

        // Earlier correction inside a multi-sentence last consumed segment also bails out.
        let inner_sent = vec![
            "第一段正常。".to_string(),
            "时间定周三，不对，应该是周四。接下来讲架构。".to_string(),
            "最后收尾。".to_string(),
        ];
        assert!(has_cross_chunk_self_correction(
            &inner_sent,
            2,
            "最后收尾。"
        ));

        // Tail-only correction retains earlier chunks.
        let tail_only = vec![
            "第一段说明目标。".to_string(),
            "会议定在周三上午。".to_string(),
            "不对，应该是周四下午。".to_string(),
        ];
        assert!(!has_cross_chunk_self_correction(
            &tail_only,
            2,
            "不对，应该是周四下午。"
        ));

        // Correction solely inside the last sentence boundary retains earlier chunks.
        let boundary_only = vec![
            "第一段说明目标。".to_string(),
            "会议定在周三，不对，应该是周四。".to_string(),
        ];
        assert!(!has_cross_chunk_self_correction(&boundary_only, 2, ""));
    }

    #[test]
    fn compose_live_overlay_preview_merges_clean_prefix_with_pass2_and_draft_tail() {
        let preview = compose_live_overlay_preview(
            "今天天气不错，",
            1,
            &["呃今天天气不错".to_string()],
            "呃今天天气不错我们晚上去吃火锅",
        );
        assert_eq!(preview, "今天天气不错，我们晚上去吃火锅");

        let with_unpolished_seg = compose_live_overlay_preview(
            "第一句完成。",
            1,
            &["第一句完成".to_string(), "第二句刚识别，".to_string()],
            "第一句完成第二句刚识别第三句还在说",
        );
        assert_eq!(with_unpolished_seg, "第一句完成。第二句刚识别，第三句还在说");

        assert_eq!(
            compose_live_overlay_preview("", 0, &[], "原始草稿"),
            "原始草稿"
        );
    }

    #[test]
    fn compose_live_overlay_preview_with_hl_handles_streaming_repairs_and_defers() {
        // Incomplete cue defers safely without dropping 150人.
        assert_eq!(
            compose_live_overlay_preview_with_hl(
                "",
                0,
                &[],
                "明天安排150人处理800件，不对",
                None,
                &[],
                None,
            ),
            "明天安排150人处理800件，不对"
        );
        // Complete self-repair previews cleanly without ITN flicker.
        assert_eq!(
            compose_live_overlay_preview_with_hl(
                "",
                0,
                &[],
                "明天安排150人处理800件，不对，180人",
                None,
                &[],
                None,
            ),
            "明天安排180人处理800件"
        );
    }

    #[tokio::test]
    async fn run_live_polish_loop_adopts_in_flight_flushes_tail_and_orders_previews() {
        let ops = VoiceOperations::default();
        let token = ops.begin();
        let release = Arc::new(AtomicBool::new(false));
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let previews = Arc::new(Mutex::new(Vec::<(String, usize)>::new()));
        let previews_cb = Arc::clone(&previews);
        let in_flight_started = Arc::new(Notify::new());
        let allow_finish = Arc::new(Notify::new());
        let started_inner = Arc::clone(&in_flight_started);
        let allow_inner = Arc::clone(&allow_finish);
        let call_idx = Arc::new(Mutex::new(0usize));

        let cb: OnChunkPolished = Arc::new(move |text, consumed| {
            previews_cb.lock().unwrap().push((text, consumed));
        });

        let task = tokio::spawn(run_live_polish_loop(
            token.clone(),
            Arc::clone(&release),
            rx,
            PunctuationStyle::Smart,
            None,
            Some(cb),
            move |raw, _prev| {
                let started = Arc::clone(&started_inner);
                let allow = Arc::clone(&allow_inner);
                let call_idx = Arc::clone(&call_idx);
                async move {
                    let n = {
                        let mut g = call_idx.lock().unwrap();
                        let cur = *g;
                        *g += 1;
                        cur
                    };
                    if n == 0 {
                        started.notify_one();
                        allow.notified().await;
                        LivePolishChunkResult::Completed {
                            cleaned_text: format!("润色:{raw}"),
                            duration_ms: 15,
                            model_used: "mock-llm".to_string(),
                            local_fallback_notice: None,
                            diag_notes: Vec::new(),
                        }
                    } else {
                        LivePolishChunkResult::Completed {
                            cleaned_text: format!("尾句:{raw}"),
                            duration_ms: 8,
                            model_used: "mock-llm".to_string(),
                            local_fallback_notice: None,
                            diag_notes: Vec::new(),
                        }
                    }
                }
            },
        ));

        let seg0 = format!("{}。", "甲".repeat(21));
        tx.send((0, seg0.clone())).unwrap();
        in_flight_started.notified().await;

        // Release key while chunk 0 is still in-flight, and send a short tail segment.
        release.store(true, Ordering::Release);
        tx.send((1, "尾巴。".to_string())).unwrap();
        drop(tx);
        allow_finish.notify_one();

        let state = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("loop finishes")
            .unwrap();
        assert!(!state.had_fallback);
        assert!(state.adopted_in_flight);
        assert_eq!(state.consumed_seg_count, 2);
        assert!(state.matches_pass2_prefix(&[seg0.clone(), "尾巴。".to_string()]));
        assert_eq!(
            state.polished_chunks,
            vec![format!("润色:{seg0}"), "尾句:尾巴。".to_string()]
        );
        assert_eq!(state.total_llm_ms, 23);

        let emitted = previews.lock().unwrap().clone();
        assert_eq!(emitted.len(), 2);
        assert_eq!(emitted[0].1, 1);
        assert_eq!(emitted[1].1, 2);
        assert!(emitted[1].0.starts_with(&emitted[0].0));
    }

    #[tokio::test]
    async fn run_live_polish_loop_cancels_immediately_on_token_abort() {
        let ops = VoiceOperations::default();
        let token = ops.begin();
        let release = Arc::new(AtomicBool::new(false));
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let started = Arc::new(Notify::new());
        let started_inner = Arc::clone(&started);

        let task = tokio::spawn(run_live_polish_loop(
            token.clone(),
            release,
            rx,
            PunctuationStyle::Smart,
            None,
            None,
            move |_raw, _prev| {
                let started = Arc::clone(&started_inner);
                async move {
                    started.notify_one();
                    std::future::pending::<LivePolishChunkResult>().await
                }
            },
        ));

        tx.send((0, format!("{}。", "测".repeat(22)))).unwrap();
        started.notified().await;

        let _ = ops.abort_current(|| {});
        let state = tokio::time::timeout(Duration::from_millis(500), task)
            .await
            .expect("cancelled promptly")
            .unwrap();
        assert_eq!(state.consumed_seg_count, 0);
        assert!(!state.adopted_in_flight);
    }

    #[tokio::test]
    async fn run_live_polish_loop_recleans_last_sentence_on_release_correction_tail() {
        let ops = VoiceOperations::default();
        let token = ops.begin();
        let release = Arc::new(AtomicBool::new(false));
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let seen_inputs = Arc::new(Mutex::new(Vec::<(String, Option<String>)>::new()));
        let seen_inner = Arc::clone(&seen_inputs);
        let previews = Arc::new(Mutex::new(Vec::<(String, usize)>::new()));
        let previews_cb = Arc::clone(&previews);

        let cb: OnChunkPolished = Arc::new(move |text, consumed| {
            previews_cb.lock().unwrap().push((text, consumed));
        });

        let task = tokio::spawn(run_live_polish_loop(
            token,
            Arc::clone(&release),
            rx,
            PunctuationStyle::Smart,
            Some("前文。".to_string()),
            Some(cb),
            move |raw, prev| {
                let seen = Arc::clone(&seen_inner);
                async move {
                    let idx = {
                        let mut g = seen.lock().unwrap();
                        let idx = g.len();
                        g.push((raw.clone(), prev));
                        idx
                    };
                    let cleaned_text = if idx == 0 {
                        "背景完成。明天开会。".to_string()
                    } else {
                        "后天开会。".to_string()
                    };
                    LivePolishChunkResult::Completed {
                        cleaned_text,
                        duration_ms: 10,
                        model_used: "mock-llm".to_string(),
                        local_fallback_notice: None,
                        diag_notes: Vec::new(),
                    }
                }
            },
        ));

        let seg0 = format!("{}。", "讲".repeat(22));
        tx.send((0, seg0)).unwrap();
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(20)).await;

        release.store(true, Ordering::Release);
        tx.send((1, "不对，改为后天。".to_string())).unwrap();
        drop(tx);

        let state = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("loop finishes")
            .unwrap();
        assert!(!state.had_fallback);
        assert!(state.adopted_in_flight);
        assert_eq!(state.reclean_chars, "明天开会。".chars().count());
        assert_eq!(
            state.polished_chunks,
            vec!["背景完成。".to_string(), "后天开会。".to_string()]
        );

        let calls = seen_inputs.lock().unwrap().clone();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].0, "明天开会。不对，改为后天。");
        assert_eq!(calls[1].1.as_deref(), Some("背景完成。"));

        let emitted = previews.lock().unwrap().clone();
        assert_eq!(emitted.last().unwrap().0, "背景完成。后天开会。");
    }
}
