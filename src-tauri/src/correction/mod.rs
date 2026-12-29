mod builtin_lexicon_u14;
pub mod disfluency;
pub mod mode_a_scorer;
pub mod normalize_format;
pub mod phonetic_lexicon;
pub mod protection;
pub mod self_repair;
pub mod types;
pub mod unicode_pack;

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

    #[test]
    fn engine_handles_real_user_spontaneous_speech_and_parenthetical_aside() {
        // 1. AI Agent sentence: CodeX -> Codex, Chemical -> Kimi Code, pause period `。或者` -> `，或者`,
        //    `这类的一个产品` -> `这类产品`, `了一个多，多Agent的一个协作` -> `了多 Agent 的协作`, CJK-Latin spacing.
        let s1 = "我觉得像市面上通用的AI Agent的产品，比如说像Claude Code，或者说像CodeX。或者像Chemical，这类的一个产品，它目前都支持了一个多，多Agent的一个协作。";
        let o1 = CorrectionEngine::run(&CorrectionInput::for_dictation(s1, true, None, &[], None));
        assert!(!o1.fact_guard_revoked, "s1 revoked: {:?}", o1.edits);
        assert_eq!(
            o1.text,
            "我觉得像市面上通用的 AI Agent 的产品，比如说像 Claude Code，或者说像 Codex，或者像 Kimi Code，这类产品，它目前都支持了多 Agent 的协作。"
        );

        // 2. Chemistry context and meta-explanation must NOT turn `Chemical` into `Kimi Code`.
        let chem = "这个chemical实验的反应很剧烈。";
        let o_chem = CorrectionEngine::run(&CorrectionInput::for_dictation(chem, true, None, &[], None));
        assert!(o_chem.text.contains("chemical"), "got {}", o_chem.text);
        let meta_chem = "我上面那句Chemical。说的其实是“kimi Code”。";
        let o_meta_chem =
            CorrectionEngine::run(&CorrectionInput::for_dictation(meta_chem, true, None, &[], None));
        assert!(o_meta_chem.text.contains("Chemical，说的其实是“kimi Code”"), "got {}", o_meta_chem.text);

        // 3. Pause periods + thinking-while-speaking `然后`/`一个` + stutters (`你发，你会发现`, `做做一个合并`, `它目前它`).
        let s2 = "我觉得。这个事情吧。应该说在元旦节来讨论。";
        let o2 = CorrectionEngine::run(&CorrectionInput::for_dictation(s2, true, None, &[], None));
        assert_eq!(o2.text, "我觉得，这个事情吧，应该说在元旦节来讨论。");

        let s3 = "目前速度看起来还是可以的。首先第一点，然后目前的。这个纯代码形式的一个。整理它目前它大概改写的一个范围是在哪里。";
        let o3 = CorrectionEngine::run(&CorrectionInput::for_dictation(s3, true, None, &[], None));
        assert!(!o3.fact_guard_revoked);
        assert!(!o3.text.contains("目前的。"), "got {}", o3.text);
        assert!(!o3.text.contains("一个。整理"), "got {}", o3.text);
        assert!(!o3.text.contains("它目前它"), "got {}", o3.text);

        let s4 = "你发，你会发现上面这一段话好像也会有一些重复的字。因为我的口头禅就是因为我喜欢边说话然后边思考嘛，然后我会说“然后”还有“一个”这个字说的比较多，但是它并没有做做一个合并。";
        let o4 = CorrectionEngine::run(&CorrectionInput::for_dictation(s4, true, None, &[], None));
        assert!(!o4.fact_guard_revoked);
        assert!(o4.text.starts_with("你会发现"), "got {}", o4.text);
        assert!(o4.text.contains("边说话边思考嘛"), "got {}", o4.text);
        assert!(o4.text.contains("“然后”还有“一个”"), "quotes must be locked: {}", o4.text);
        assert!(o4.text.contains("做一个合并"), "got {}", o4.text);
        assert!(!o4.text.contains("做做一个"), "got {}", o4.text);

        let s5 = "然后做完这些优化之后，然后我需要你再告诉我一下，然后并且需要全面的阐述一下，你是怎么样通过H L启发式学习，然后用模型，然后写出这些代码来的。";
        let o5 = CorrectionEngine::run(&CorrectionInput::for_dictation(s5, true, None, &[], None));
        assert!(!o5.fact_guard_revoked);
        assert!(o5.text.contains("HL 启发式学习"), "got {}", o5.text);
        assert!(!o5.text.contains("然后"), "excessive thinking-pause 然后 should be cleaned: {}", o5.text);

        // 4. WeChat-style parenthetical aside for `特别是` + strict meta/quote protection.
        let a1 = "今天要把核心接口测完，特别是登录和支付这两块，明天直接上线。";
        let oa1 = CorrectionEngine::run(&CorrectionInput::for_dictation(a1, true, None, &[], None));
        assert_eq!(oa1.text, "今天要把核心接口测完（特别是登录和支付这2块），明天直接上线。");

        let a2 = "这个纯代码引擎速度很快，特别是离线模式下。";
        let oa2 = CorrectionEngine::run(&CorrectionInput::for_dictation(a2, true, None, &[], None));
        assert_eq!(oa2.text, "这个纯代码引擎速度很快（特别是离线模式下）。");

        let a_meta = "我在说“特别是”这3个字的时候，它会自动给我打一个括号。然后。来表达这个就是这个话题以外的一个延伸。";
        let oa_meta = CorrectionEngine::run(&CorrectionInput::for_dictation(a_meta, true, None, &[], None));
        assert!(oa_meta.text.contains("“特别是”这3个字的时候"), "meta quote must stay untouched: {}", oa_meta.text);
        assert!(oa_meta.text.contains("打一个括号，来表达这个话题以外的延伸。"), "got {}", oa_meta.text);
    }
}
