pub mod disfluency;
pub mod normalize_format;
pub mod phonetic_lexicon;
pub mod protection;
pub mod self_repair;
pub mod types;

use std::time::Instant;

use crate::domain::PunctuationStyle;
use crate::personal_memory::PersonalMemoryStore;

pub use types::*;

/// Pure-code 6-stage HL correction engine covering Scenarios 01–16.
pub struct CorrectionEngine;

impl CorrectionEngine {
    /// Runs the stateless 6-stage pipeline on a single ASR snapshot:
    /// 1. Protection mask + relational snapshot
    /// 2. Recognition repairs (Scenarios 01–04)
    /// 3. Self-repair & streaming revision resolution (Scenarios 08–12, 15) — returns early on `deferred`
    /// 4. Disfluency / stutter / half-sentence cleanup (Scenarios 05–07)
    /// 5. Configurable ITN + spoken punctuation + structured lists (Scenarios 13–14)
    /// 6. Relational FactGuard verification (Scenario 16) with safe revoke fallback
    pub fn run(input: &CorrectionInput<'_>) -> CorrectionOutcome {
        let started = Instant::now();
        let raw = input.raw;
        if raw.trim().is_empty() {
            return CorrectionOutcome::keep(raw, started.elapsed().as_micros() as u64);
        }

        // Stage 1: Build initial protection mask and relational snapshot.
        let base_mask = protection::build_protection_mask(raw);
        let snapshot = protection::capture_relational_snapshot(raw);
        let utterance_locked = base_mask.is_fully_protected_utterance();

        let mut current = raw.to_string();
        let mut edits: Vec<AppliedEdit> = Vec::new();

        // Stage 2: Recognition repairs (homophones, personal memory/hotwords, mixed CJK-EN, omissions).
        if !utterance_locked {
            let (after_rec, mut rec_edits) =
                phonetic_lexicon::apply_recognition_repairs(&current, &base_mask, input);
            current = after_rec;
            edits.append(&mut rec_edits);
        }

        // Stage 3: Active self-repairs & streaming frame revision.
        // If deferred (incomplete trailing cue or ambiguous target), return immediately so
        // downstream filler/ITN stages never mangle an in-progress utterance.
        let repair_out = self_repair::apply_self_repairs(&current, input);
        let needs_llm_escalation = repair_out.needs_llm_escalation;
        if repair_out.deferred {
            let mut deferred_edits = edits;
            deferred_edits.extend(repair_out.edits);
            return CorrectionOutcome {
                text: raw.to_string(),
                edits: deferred_edits,
                deferred: true,
                needs_llm_escalation,
                fact_guard_revoked: false,
                elapsed_us: started.elapsed().as_micros() as u64,
            };
        }
        current = repair_out.text;
        edits.extend(repair_out.edits);

        // Stage 4: Disfluency cleanup (fillers, stutters, half-sentence aborts).
        let mut active_mask: std::borrow::Cow<'_, ProtectionMask> =
            if current != raw {
                std::borrow::Cow::Owned(refresh_mask(&current, &base_mask))
            } else {
                std::borrow::Cow::Borrowed(&base_mask)
            };
        let mut mask_dirty = false;
        if !utterance_locked {
            let (after_dis, mut dis_edits) =
                disfluency::apply_disfluency_cleanup(&current, &active_mask, input);
            if !dis_edits.is_empty() && after_dis != current {
                mask_dirty = true;
            }
            current = after_dis;
            edits.append(&mut dis_edits);
        }

        // Stage 5: Configurable ITN, spoken punctuation, and structured list formatting.
        if !utterance_locked {
            if mask_dirty {
                active_mask = std::borrow::Cow::Owned(refresh_mask(&current, &base_mask));
            }
            let (after_norm, mut norm_edits) =
                normalize_format::apply_normalization_and_formatting(&current, &active_mask, input);
            current = after_norm;
            edits.append(&mut norm_edits);
        }

        // Stage 6: Relational FactGuard integrity verification.
        let mut fact_guard_revoked = false;
        if let Err(reason) = protection::verify_relational_integrity(&snapshot, &current, &edits) {
            fact_guard_revoked = true;
            edits.push(AppliedEdit {
                scenario_id: 16,
                op: EditOpKind::Revoke,
                old_text: current,
                new_text: raw.to_string(),
                reason: format!("fact_guard_revoked: {reason}"),
            });
            current = raw.to_string();
        }

        CorrectionOutcome {
            text: current,
            edits,
            deferred: false,
            needs_llm_escalation,
            fact_guard_revoked,
            elapsed_us: started.elapsed().as_micros() as u64,
        }
    }

    /// Stateless fast streaming preview helper for overlay updates (`rt.partial_text`).
    /// Runs with `is_final: false`, `enable_structured_list: false`, and `enable_itn: false`
    /// so mid-stream numbers don't flicker while self-repair/stutter/filler previews stay crisp.
    pub fn preview_streaming_draft(
        raw: &str,
        app_context: Option<&str>,
        user_hotwords: &[String],
        memory: Option<&PersonalMemoryStore>,
    ) -> String {
        if raw.trim().is_empty() {
            return raw.to_string();
        }
        let input = CorrectionInput {
            raw,
            is_final: false,
            app_context,
            user_hotwords,
            memory,
            enable_itn: false,
            enable_thousands_sep: false,
            enable_24h_time: false,
            enable_spoken_punct: false,
            enable_structured_list: false,
            punctuation_style: PunctuationStyle::Smart,
            allow_chained_repairs: true,
            allow_decimal_repairs: true,
        };
        let outcome = Self::run(&input);
        if outcome.deferred || outcome.fact_guard_revoked {
            raw.to_string()
        } else {
            outcome.text
        }
    }
}

fn refresh_mask(current: &str, base_mask: &ProtectionMask) -> ProtectionMask {
    let mut refreshed = protection::build_protection_mask(current);
    refreshed.is_meta_preserve_utterance |= base_mask.is_meta_preserve_utterance;
    refreshed.is_imperative_edit_command |= base_mask.is_imperative_edit_command;
    refreshed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_runs_full_six_stage_pipeline_on_structured_list_without_revoke() {
        let raw = "我现在有三个问题第一个问题是人效比较低第二个问题是成本比较高第三个问题是人员流失严重你觉得应该怎么解决";
        let input = CorrectionInput::for_dictation(raw, true, None, &[], None);
        let out = CorrectionEngine::run(&input);
        assert!(!out.fact_guard_revoked, "edits={:?}", out.edits);
        assert!(!out.deferred);
        assert_eq!(
            out.text,
            "我现在有三个问题：\n\n1. 人效比较低。\n2. 成本比较高。\n3. 人员流失严重。\n\n你觉得应该怎么解决？"
        );
    }

    #[test]
    fn engine_short_circuits_deferred_before_disfluency_and_itn() {
        let raw = "呃明天安排一百五十人处理八百件，不对";
        let input = CorrectionInput::for_dictation(raw, false, None, &[], None);
        let out = CorrectionEngine::run(&input);
        assert!(out.deferred);
        assert_eq!(out.text, raw);
    }

    #[test]
    fn engine_preview_streaming_draft_avoids_itn_flicker_and_lists() {
        let raw = "第一项成本五百元第二项效率";
        let preview = CorrectionEngine::preview_streaming_draft(raw, None, &[], None);
        assert_eq!(preview, raw);
        let repaired = CorrectionEngine::preview_streaming_draft(
            "明天安排150人处理800件，不对，180人",
            None,
            &[],
            None,
        );
        assert_eq!(repaired, "明天安排180人处理800件");
    }

    #[test]
    fn engine_preserves_meta_utterance_and_locked_spans_end_to_end() {
        let quoted = "他说“明天开会，不对，后天”";
        let out_q = CorrectionEngine::run(&CorrectionInput::for_dictation(quoted, true, None, &[], None));
        assert_eq!(out_q.text, quoted);
        assert!(!out_q.fact_guard_revoked);

        let cmd = "请把明天改成后天";
        let out_c = CorrectionEngine::run(&CorrectionInput::for_dictation(cmd, true, None, &[], None));
        assert_eq!(out_c.text, cmd);
        assert!(!out_c.fact_guard_revoked);
    }

    #[test]
    fn engine_handles_empty_whitespace_and_pure_english_fast() {
        let empty = CorrectionEngine::run(&CorrectionInput::for_dictation("   ", true, None, &[], None));
        assert_eq!(empty.text, "   ");
        assert!(!empty.deferred);
        assert!(!empty.fact_guard_revoked);

        let english = "About 10 years ago, deep learning transformed modern speech recognition systems.";
        let out = CorrectionEngine::run(&CorrectionInput::for_dictation(english, true, None, &[], None));
        assert_eq!(out.text, english);
        assert!(!out.fact_guard_revoked);
    }

    #[test]
    fn engine_keeps_directional_values_and_bounds_after_itn() {
        let raw = "成本从零点二二下降到零点一八，人数不超过一百五十人";
        let out = CorrectionEngine::run(&CorrectionInput::for_dictation(raw, true, None, &[], None));
        assert!(!out.fact_guard_revoked, "edits={:?}", out.edits);
        assert_eq!(out.text, "成本从0.22下降到0.18，人数不超过150人");
    }
}
