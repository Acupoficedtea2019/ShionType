use super::vault_repo::VaultRepositoryService;
use super::voice_operation::VoiceOperationToken;
use crate::domain::RecordScope;
use crate::personal_memory::ExternalCorrectionCandidate;
use crate::platform::{self, FocusedFieldSnapshot};
use pinyin::{ToPinyin, ToPinyinMulti};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

pub const SETTLE_DELAY: Duration = Duration::from_millis(200);
pub const POLL_INTERVAL: Duration = Duration::from_millis(500);
pub const TRACK_IDLE_TIMEOUT: Duration = Duration::from_secs(12);
pub const TRACK_MAX_DURATION: Duration = Duration::from_secs(40);

const DIFF_WINDOW_CHARS: usize = 1200;
const MAX_DIFF_TOKENS: usize = 400;
const MAX_REPLACEMENT_HUNKS: usize = 3;
const MAX_CJK_SPAN_CHARS: usize = 6;
const MAX_LATIN_WORDS: usize = 4;
const MAX_TERM_CHARS: usize = 40;
const MAX_DEFERRED_ITEMS: usize = 64;

#[derive(Clone, Debug)]
struct DeferredExternalBatch {
    scope: RecordScope,
    candidates: Vec<ExternalCorrectionCandidate>,
    app_context: Option<String>,
    captured_date: String,
}

pub struct EditLearningService {
    generation: AtomicU64,
    commit_lock: Mutex<()>,
    deferred_queue: Mutex<Vec<DeferredExternalBatch>>,
}

impl Default for EditLearningService {
    fn default() -> Self {
        Self::new()
    }
}

impl EditLearningService {
    pub fn new() -> Self {
        Self {
            generation: AtomicU64::new(0),
            commit_lock: Mutex::new(()),
            deferred_queue: Mutex::new(Vec::new()),
        }
    }

    pub fn invalidate(&self) {
        let _guard = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn clear_deferred(&self) {
        if let Ok(mut q) = self.deferred_queue.lock() {
            q.clear();
        }
    }

    pub fn flush_deferred(&self, app: &AppHandle, repo: &VaultRepositoryService) {
        let drained = {
            let Ok(mut q) = self.deferred_queue.lock() else {
                return;
            };
            if q.is_empty() {
                return;
            }
            std::mem::take(&mut *q)
        };
        for batch in drained {
            let _ = repo.ingest_external_edit_candidates(
                app,
                batch.scope,
                &batch.candidates,
                batch.app_context.as_deref(),
                &batch.captured_date,
            );
        }
    }

    pub fn start_observation(
        &self,
        app: AppHandle,
        scope: RecordScope,
        inserted: String,
        app_context: Option<String>,
        token: VoiceOperationToken,
    ) {
        if inserted.trim().is_empty() || token.is_aborted() {
            return;
        }
        let st_check = app.state::<super::AppState>();
        if !st_check.repo.is_auto_learn_enabled(scope) {
            return;
        }

        let my_gen = {
            let _guard = self.commit_lock.lock().unwrap_or_else(|e| e.into_inner());
            self.generation.fetch_add(1, Ordering::SeqCst) + 1
        };
        let captured_date = chrono::Local::now().format("%Y-%m-%d").to_string();

        let _ = std::thread::Builder::new()
            .name("shion-edit-learning".to_string())
            .spawn(move || {
                let is_current = || -> bool {
                    let st = app.state::<super::AppState>();
                    st.edit_learning.generation.load(Ordering::SeqCst) == my_gen
                        && !token.is_aborted()
                        && st.repo.is_auto_learn_enabled(scope)
                };

                std::thread::sleep(SETTLE_DELAY);
                if !is_current() {
                    return;
                }

                let Some(start) = platform::read_focused_field_snapshot() else {
                    return;
                };
                let Some(mut session) = EditSession::begin(&start, &inserted, Instant::now())
                else {
                    return;
                };

                let edited_opt = loop {
                    std::thread::sleep(POLL_INTERVAL);
                    if !is_current() {
                        return;
                    }
                    let latest = platform::read_focused_field_snapshot();
                    match session.poll(latest.as_ref(), Instant::now()) {
                        PollOutcome::Continue => {}
                        PollOutcome::Finish(edited) => break edited,
                        PollOutcome::Abort => return,
                    }
                };

                let Some(edited) = edited_opt else {
                    return;
                };
                let candidates =
                    extract_external_corrections(session.original(), &edited, session.inserted());
                if candidates.is_empty() {
                    return;
                }

                let st = app.state::<super::AppState>();
                let _guard = st
                    .edit_learning
                    .commit_lock
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if st.edit_learning.generation.load(Ordering::SeqCst) != my_gen
                    || token.is_aborted()
                    || !st.repo.is_auto_learn_enabled(scope)
                {
                    return;
                }

                if st.repo.is_vault_unlocked_or_uninitialized() {
                    let count = st.repo.ingest_external_edit_candidates(
                        &app,
                        scope,
                        &candidates,
                        app_context.as_deref(),
                        &captured_date,
                    );
                    if count > 0 {
                        st.bus.append_diag(&format!(
                            "[edit_learning] captured {count} external correction rule(s)"
                        ));
                    }
                } else if let Ok(mut q) = st.edit_learning.deferred_queue.lock() {
                    if q.len() >= MAX_DEFERRED_ITEMS {
                        q.remove(0);
                    }
                    q.push(DeferredExternalBatch {
                        scope,
                        candidates,
                        app_context,
                        captured_date,
                    });
                    st.bus.append_diag("[edit_learning] vault locked; queued external candidates until unlock");
                }
            });
    }
}

pub fn normalize_text(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !matches!(
                c,
                '\r' | '\n'
                    | '\u{200B}'
                    | '\u{200C}'
                    | '\u{200D}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{FEFF}'
            )
        })
        .collect()
}

pub fn includes_inserted_text(field: &str, inserted: &str) -> bool {
    let norm_ins = normalize_text(inserted);
    if norm_ins.trim().is_empty() {
        return false;
    }
    normalize_text(field).contains(&norm_ins)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modification {
    pub added: usize,
    pub removed: usize,
    pub is_large: bool,
}

fn take_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

pub fn analyse_modification(original: &str, current: &str) -> Modification {
    let a: Vec<char> = normalize_text(&take_chars(original, DIFF_WINDOW_CHARS))
        .chars()
        .collect();
    let b: Vec<char> = normalize_text(&take_chars(current, DIFF_WINDOW_CHARS))
        .chars()
        .collect();
    let common = lcs_len(&a, &b);
    let removed = a.len().saturating_sub(common);
    let added = b.len().saturating_sub(common);
    let base = a.len().max(1) as f64;
    let is_large = (current.chars().count() as f64) < (original.chars().count() as f64) * 0.2
        || (removed as f64) > base * 0.5
        || ((added + removed) as f64) > base * 2.0;
    Modification {
        added,
        removed,
        is_large,
    }
}

fn lcs_len<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    let mut prev = vec![0usize; b.len() + 1];
    let mut curr = vec![0usize; b.len() + 1];
    for item_a in a {
        for (j, item_b) in b.iter().enumerate() {
            curr[j + 1] = if item_a == item_b {
                prev[j] + 1
            } else {
                prev[j + 1].max(curr[j])
            };
        }
        std::mem::swap(&mut prev, &mut curr);
        curr.fill(0);
    }
    prev[b.len()]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PollOutcome {
    Continue,
    Finish(Option<String>),
    Abort,
}

#[derive(Debug)]
pub struct EditSession {
    identity: (i32, u64),
    original: String,
    inserted: String,
    last_value: String,
    last_stable: Option<String>,
    started: Instant,
    edit_idle_deadline: Option<Instant>,
}

impl EditSession {
    pub fn begin(snapshot: &FocusedFieldSnapshot, inserted: &str, now: Instant) -> Option<Self> {
        if !snapshot.editable
            || snapshot.secure
            || inserted.trim().is_empty()
            || !includes_inserted_text(&snapshot.value, inserted)
        {
            return None;
        }
        Some(Self {
            identity: snapshot.identity,
            original: snapshot.value.clone(),
            inserted: inserted.to_string(),
            last_value: snapshot.value.clone(),
            last_stable: None,
            started: now,
            edit_idle_deadline: None,
        })
    }

    pub fn original(&self) -> &str {
        &self.original
    }

    pub fn inserted(&self) -> &str {
        &self.inserted
    }

    pub fn poll(&mut self, snapshot: Option<&FocusedFieldSnapshot>, now: Instant) -> PollOutcome {
        let Some(snapshot) = snapshot else {
            return PollOutcome::Finish(self.last_stable.take());
        };
        if snapshot.identity != self.identity || snapshot.secure || !snapshot.editable {
            return PollOutcome::Finish(self.last_stable.take());
        }
        if snapshot.value.trim().is_empty() {
            return PollOutcome::Finish(self.last_stable.take());
        }
        if analyse_modification(&self.original, &snapshot.value).is_large {
            return PollOutcome::Abort;
        }
        if snapshot.value != self.last_value {
            if !includes_inserted_text(&snapshot.value, &self.inserted) {
                self.edit_idle_deadline = Some(now + TRACK_IDLE_TIMEOUT);
            }
            self.last_value = snapshot.value.clone();
        }
        self.last_stable = Some(snapshot.value.clone());
        if now.duration_since(self.started) >= TRACK_MAX_DURATION
            || self.edit_idle_deadline.is_some_and(|d| now >= d)
        {
            return PollOutcome::Finish(self.last_stable.take());
        }
        PollOutcome::Continue
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokenKind {
    Word,
    Ideograph,
    Punct,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Token {
    text: String,
    start: usize,
    end: usize,
    kind: TokenKind,
}

fn is_ideograph(c: char) -> bool {
    matches!(
        c as u32,
        0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFF66..=0xFF9F
            | 0x20000..=0x2A6DF
    )
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() && !is_ideograph(c)
}

fn tokenize(text: &[char]) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        let kind = if is_ideograph(c) {
            i += 1;
            TokenKind::Ideograph
        } else if is_word_char(c) {
            i += 1;
            while i < text.len() {
                let next = text.get(i + 1).copied();
                if is_word_char(text[i]) {
                    i += 1;
                } else if matches!(text[i], '-' | '_' | '.' | '\'' | '’')
                    && next.is_some_and(is_word_char)
                {
                    i += 2;
                } else if matches!(text[i], '+' | '#') {
                    i += 1;
                } else {
                    break;
                }
            }
            TokenKind::Word
        } else {
            i += 1;
            TokenKind::Punct
        };
        tokens.push(Token {
            text: text[start..i].iter().collect(),
            start,
            end: i,
            kind,
        });
    }
    tokens
}

fn rfind_chars(haystack: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .rposition(|w| w == needle)
}

fn replacement_hunks(before: &[Token], after: &[Token]) -> Vec<(Vec<Token>, Vec<Token>)> {
    let n = before.len();
    let m = after.len();
    let mut table = vec![vec![0u16; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i][j] = if before[i].text == after[j].text {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }

    let mut hunks = Vec::new();
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    let flush = |removed: &mut Vec<Token>, added: &mut Vec<Token>, hunks: &mut Vec<_>| {
        removed.retain(|t: &Token| t.kind != TokenKind::Punct);
        added.retain(|t: &Token| t.kind != TokenKind::Punct);
        if !removed.is_empty() && !added.is_empty() {
            hunks.push((std::mem::take(removed), std::mem::take(added)));
        }
        removed.clear();
        added.clear();
    };
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && before[i].text == after[j].text {
            flush(&mut removed, &mut added, &mut hunks);
            i += 1;
            j += 1;
        } else if j < m && (i == n || table[i][j + 1] >= table[i + 1][j]) {
            added.push(after[j].clone());
            j += 1;
        } else {
            removed.push(before[i].clone());
            i += 1;
        }
    }
    flush(&mut removed, &mut added, &mut hunks);
    hunks
}

fn fuzzy_syllable(s: &str) -> String {
    let mut out = s.to_ascii_lowercase();
    if let Some(rest) = out.strip_prefix("zh") {
        out = format!("z{rest}");
    } else if let Some(rest) = out.strip_prefix("ch") {
        out = format!("c{rest}");
    } else if let Some(rest) = out.strip_prefix("sh") {
        out = format!("s{rest}");
    } else if let Some(rest) = out.strip_prefix('l') {
        out = format!("n{rest}");
    }
    if let Some(stem) = out.strip_suffix("ing") {
        out = format!("{stem}in");
    } else if let Some(stem) = out.strip_suffix("eng") {
        out = format!("{stem}en");
    } else if let Some(stem) = out.strip_suffix("ang") {
        out = format!("{stem}an");
    }
    out
}

fn char_pinyins_fuzzy(ch: char) -> Vec<String> {
    if !is_ideograph(ch) {
        return Vec::new();
    }
    if let Some(multi) = ch.to_pinyin_multi() {
        let mut list: Vec<String> = multi.into_iter().map(|p| fuzzy_syllable(p.plain())).collect();
        if !list.is_empty() {
            list.sort();
            list.dedup();
            return list;
        }
    }
    if let Some(single) = ch.to_pinyin() {
        return vec![fuzzy_syllable(single.plain())];
    }
    Vec::new()
}

fn cjk_chars(s: &str) -> Vec<char> {
    s.chars().filter(|c| is_ideograph(*c)).collect()
}

fn single_char_pinyin_sim(a: char, b: char) -> f32 {
    if a == b {
        return 1.0;
    }
    let pa = char_pinyins_fuzzy(a);
    let pb = char_pinyins_fuzzy(b);
    if pa.is_empty() || pb.is_empty() {
        return 0.0;
    }
    if pa.iter().any(|x| pb.contains(x)) {
        return 1.0;
    }
    let mut best = 0.0f32;
    for sa in &pa {
        let ca: Vec<char> = sa.chars().collect();
        for sb in &pb {
            let cb: Vec<char> = sb.chars().collect();
            let common = lcs_len(&ca, &cb);
            let max_len = ca.len().max(cb.len()).max(1);
            let score = common as f32 / max_len as f32;
            if score > best {
                best = score;
            }
        }
    }
    best
}

fn pinyin_similarity(wrong: &str, right: &str) -> f32 {
    let cw = cjk_chars(wrong);
    let cr = cjk_chars(right);
    if cw.is_empty() || cr.is_empty() {
        return 0.0;
    }
    if cw.len() == cr.len() {
        let sum: f32 = cw
            .iter()
            .zip(&cr)
            .map(|(a, b)| single_char_pinyin_sim(*a, *b))
            .sum();
        return sum / cw.len() as f32;
    }
    if cw.len().abs_diff(cr.len()) <= 1 {
        let joined_w: Vec<char> = cw
            .iter()
            .flat_map(|c| char_pinyins_fuzzy(*c).into_iter().next().unwrap_or_default().chars().collect::<Vec<_>>())
            .collect();
        let joined_r: Vec<char> = cr
            .iter()
            .flat_map(|c| char_pinyins_fuzzy(*c).into_iter().next().unwrap_or_default().chars().collect::<Vec<_>>())
            .collect();
        let common = lcs_len(&joined_w, &joined_r);
        let max_len = joined_w.len().max(joined_r.len()).max(1);
        return common as f32 / max_len as f32;
    }
    0.0
}

fn starts_sentence(text: &[char], index: usize) -> bool {
    text[..index]
        .iter()
        .rev()
        .find(|c| !c.is_whitespace())
        .is_none_or(|c| matches!(c, '.' | '!' | '?' | '。' | '！' | '？' | '…' | ':' | '：'))
}

fn is_numeric_or_temporal_token(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return false;
    }
    const NUM_UNITS: &[char] = &[
        '零', '一', '二', '两', '三', '四', '五', '六', '七', '八', '九', '十', '百', '千', '万',
        '亿', '第', '点', '分', '秒', '号', '日', '月', '年', '块', '元', '个', '次', '条', '版',
        '方', '案', '天', '周', '岁', '%', '％', '.', '-', ':', '/',
    ];
    let has_digit = t.chars().any(|c| {
        c.is_ascii_digit()
            || matches!(
                c,
                '零' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十'
            )
    });
    has_digit && t.chars().all(|c| c.is_ascii_digit() || NUM_UNITS.contains(&c))
}

fn is_common_intent_swap(wrong: &str, right: &str) -> bool {
    const STOP_WORDS: &[&str] = &[
        "我", "你", "他", "她", "它", "我们", "你们", "他们", "的", "了", "吗", "呢", "吧",
        "啊", "这", "那", "这个", "那个", "是", "不", "有", "在", "去", "来", "要", "会", "能",
        "今天", "明天", "昨天", "上午", "下午", "晚上", "刚才", "现在", "待会", "马上", "这里",
        "那里", "因为", "所以", "如果", "但是", "然后", "或者", "并且",
    ];
    let w = wrong.trim();
    let r = right.trim();
    (STOP_WORDS.contains(&w) || STOP_WORDS.contains(&r)) && pinyin_similarity(w, r) < 0.7
}

fn contains_self_repair_marker(s: &str) -> bool {
    const MARKERS: &[&str] = &[
        "不对", "说错了", "打错了", "搞错了", "口误", "更正一下", "重说一下", "重新说",
        "前面不算", "改成", "换成", "改到", "算了",
    ];
    MARKERS.iter().any(|m| s.contains(m))
}

fn is_proper_or_english_fix(
    wrong: &str,
    right: &str,
    removed: &[Token],
    added: &[Token],
    at_sentence_start: bool,
) -> bool {
    let chars: Vec<char> = right.chars().collect();
    if chars.len() < 2 || chars.len() > MAX_TERM_CHARS {
        return false;
    }
    let words = added.iter().filter(|t| t.kind == TokenKind::Word).count();
    if words == 0 || words > MAX_LATIN_WORDS {
        return false;
    }

    let lower = right.to_ascii_lowercase();
    let wrong_lower = wrong.to_ascii_lowercase();
    let inner_upper = chars.iter().skip(1).any(|c| c.is_uppercase());
    if lower.replace(' ', "") == wrong_lower.replace(' ', "") {
        return inner_upper || (chars[0].is_uppercase() && !at_sentence_start);
    }

    let wrong_has_cjk = wrong.chars().any(is_ideograph);
    let right_has_alpha = chars.iter().any(|c| c.is_ascii_alphabetic());
    let mixed_alnum =
        chars.iter().any(|c| c.is_ascii_digit()) && chars.iter().any(|c| c.is_ascii_alphabetic());
    let joined = chars
        .windows(2)
        .any(|p| matches!(p[0], '.' | '-' | '_' | '+' | '#') && p[1].is_alphanumeric())
        || right.ends_with("++")
        || right.ends_with('#');
    let leading_upper = chars[0].is_uppercase() && !at_sentence_start;
    let merged = words == 1 && removed.len() >= 2 && right_has_alpha;

    inner_upper
        || mixed_alnum
        || joined
        || leading_upper
        || merged
        || (wrong_has_cjk && right_has_alpha && chars.len() >= 2)
}

fn span_from_tokens(slice: &[char], tokens: &[Token]) -> Option<(usize, usize, String)> {
    let first = tokens.first()?;
    let last = tokens.last()?;
    let text: String = slice[first.start..last.end].iter().collect();
    Some((first.start, last.end, text.trim().to_string()))
}

fn expand_single_char_homophone(
    inserted: &[char],
    edited_inserted: &[char],
    rem: &Token,
    add: &Token,
) -> Option<(String, String, f32)> {
    let wc = rem.text.chars().next()?;
    let rc = add.text.chars().next()?;
    if single_char_pinyin_sim(wc, rc) < 0.70 {
        return None;
    }
    if rem.start >= 1
        && add.start >= 1
        && is_ideograph(inserted[rem.start - 1])
        && is_ideograph(edited_inserted[add.start - 1])
        && inserted[rem.start - 1] == edited_inserted[add.start - 1]
    {
        let w: String = inserted[rem.start - 1..rem.end].iter().collect();
        let r: String = edited_inserted[add.start - 1..add.end].iter().collect();
        return Some((w, r, single_char_pinyin_sim(wc, rc)));
    }
    if rem.end < inserted.len()
        && add.end < edited_inserted.len()
        && is_ideograph(inserted[rem.end])
        && is_ideograph(edited_inserted[add.end])
        && inserted[rem.end] == edited_inserted[add.end]
    {
        let w: String = inserted[rem.start..rem.end + 1].iter().collect();
        let r: String = edited_inserted[add.start..add.end + 1].iter().collect();
        return Some((w, r, single_char_pinyin_sim(wc, rc)));
    }
    None
}

pub fn extract_external_corrections(
    original: &str,
    edited: &str,
    inserted: &str,
) -> Vec<ExternalCorrectionCandidate> {
    if edited.trim().is_empty() || includes_inserted_text(edited, inserted) {
        return Vec::new();
    }
    if analyse_modification(original, edited).is_large {
        return Vec::new();
    }

    let original: Vec<char> = normalize_text(original).chars().collect();
    let edited: Vec<char> = normalize_text(edited).chars().collect();
    let inserted_chars: Vec<char> = normalize_text(inserted).chars().collect();
    let Some(start) = rfind_chars(&original, &inserted_chars) else {
        return Vec::new();
    };
    let end = start + inserted_chars.len();

    let mut prefix = 0;
    while prefix < original.len() && prefix < edited.len() && original[prefix] == edited[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < original.len() - prefix
        && suffix < edited.len() - prefix
        && original[original.len() - 1 - suffix] == edited[edited.len() - 1 - suffix]
    {
        suffix += 1;
    }
    // Never learn edits outside the dictated span.
    if prefix < start || original.len() - suffix > end {
        return Vec::new();
    }
    let edited_end = edited.len().saturating_sub(original.len() - end);
    if edited_end <= start {
        return Vec::new();
    }
    let edited_inserted = &edited[start..edited_end];

    let before = tokenize(&inserted_chars);
    let after = tokenize(edited_inserted);
    if before.len() > MAX_DIFF_TOKENS || after.len() > MAX_DIFF_TOKENS {
        return Vec::new();
    }
    let hunks = replacement_hunks(&before, &after);
    if hunks.is_empty() || hunks.len() > MAX_REPLACEMENT_HUNKS {
        return Vec::new();
    }

    let mut out = Vec::new();
    for (removed, added) in hunks {
        if removed.len() == 1
            && added.len() == 1
            && removed[0].kind == TokenKind::Ideograph
            && added[0].kind == TokenKind::Ideograph
        {
            if let Some((w, r, sim)) = expand_single_char_homophone(
                &inserted_chars,
                edited_inserted,
                &removed[0],
                &added[0],
            ) {
                if !is_common_intent_swap(&w, &r)
                    && !is_numeric_or_temporal_token(&w)
                    && !is_numeric_or_temporal_token(&r)
                {
                    out.push(ExternalCorrectionCandidate {
                        wrong: w,
                        right: r,
                        confidence: (0.84 + sim * 0.08).min(0.94),
                        auto_approve_eligible: true,
                    });
                }
            }
            continue;
        }

        let Some((w_start, _w_end, wrong)) = span_from_tokens(&inserted_chars, &removed) else {
            continue;
        };
        let Some((r_start, _r_end, right)) = span_from_tokens(edited_inserted, &added) else {
            continue;
        };
        let _ = w_start;

        if wrong.is_empty()
            || right.is_empty()
            || wrong == right
            || right.chars().count() > MAX_TERM_CHARS
            || wrong.chars().count() > MAX_TERM_CHARS
            || is_numeric_or_temporal_token(&wrong)
            || is_numeric_or_temporal_token(&right)
            || is_common_intent_swap(&wrong, &right)
            || contains_self_repair_marker(&wrong)
            || contains_self_repair_marker(&right)
        {
            continue;
        }

        let proper_fix = is_proper_or_english_fix(
            &wrong,
            &right,
            &removed,
            &added,
            starts_sentence(edited_inserted, r_start),
        );
        if proper_fix {
            out.push(ExternalCorrectionCandidate {
                wrong,
                right,
                confidence: 0.91,
                auto_approve_eligible: true,
            });
            continue;
        }

        let w_cjk = removed.iter().filter(|t| t.kind == TokenKind::Ideograph).count();
        let r_cjk = added.iter().filter(|t| t.kind == TokenKind::Ideograph).count();
        let w_words = removed.iter().filter(|t| t.kind == TokenKind::Word).count();
        let r_words = added.iter().filter(|t| t.kind == TokenKind::Word).count();

        if w_words == 0 && r_words == 0 && (2..=MAX_CJK_SPAN_CHARS).contains(&r_cjk) && w_cjk <= MAX_CJK_SPAN_CHARS {
            let sim = pinyin_similarity(&wrong, &right);
            if sim >= 0.65 {
                out.push(ExternalCorrectionCandidate {
                    wrong,
                    right,
                    confidence: 0.88,
                    auto_approve_eligible: true,
                });
            } else if (2..=4).contains(&r_cjk) && (2..=4).contains(&w_cjk) {
                out.push(ExternalCorrectionCandidate {
                    wrong,
                    right,
                    confidence: 0.72,
                    auto_approve_eligible: false,
                });
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(pid: i32, hash: u64, value: &str, editable: bool, secure: bool) -> FocusedFieldSnapshot {
        FocusedFieldSnapshot {
            identity: (pid, hash),
            value: value.to_string(),
            editable,
            secure,
        }
    }

    #[test]
    fn edit_session_enforces_all_boundaries_and_40s_cap_12s_idle() {
        let t0 = Instant::now();
        // Rejects non-editable, secure, or missing inserted text
        assert!(EditSession::begin(&snap(10, 1, "hello", false, false), "hello", t0).is_none());
        assert!(EditSession::begin(&snap(10, 1, "hello", true, true), "hello", t0).is_none());
        assert!(EditSession::begin(&snap(10, 1, "other", true, false), "hello", t0).is_none());

        // Settles 12s after user finishes editing
        let mut s1 =
            EditSession::begin(&snap(10, 1, "前缀 接口包错", true, false), "接口包错", t0).unwrap();
        assert_eq!(
            s1.poll(Some(&snap(10, 1, "前缀 接口包错", true, false)), t0 + Duration::from_secs(5)),
            PollOutcome::Continue
        );
        assert_eq!(
            s1.poll(Some(&snap(10, 1, "前缀 接口报错", true, false)), t0 + Duration::from_secs(6)),
            PollOutcome::Continue
        );
        assert_eq!(
            s1.poll(Some(&snap(10, 1, "前缀 接口报错", true, false)), t0 + Duration::from_secs(17)),
            PollOutcome::Continue
        );
        assert_eq!(
            s1.poll(Some(&snap(10, 1, "前缀 接口报错", true, false)), t0 + Duration::from_secs(18)),
            PollOutcome::Finish(Some("前缀 接口报错".to_string()))
        );

        // Chat empty-on-send & identity switch settle immediately with last_stable
        let mut s2 = EditSession::begin(&snap(10, 2, "克劳德写代码", true, false), "克劳德写代码", t0).unwrap();
        assert_eq!(
            s2.poll(Some(&snap(10, 2, "Claude写代码", true, false)), t0 + Duration::from_secs(1)),
            PollOutcome::Continue
        );
        assert_eq!(
            s2.poll(Some(&snap(10, 2, "   ", true, false)), t0 + Duration::from_secs(2)),
            PollOutcome::Finish(Some("Claude写代码".to_string()))
        );

        let mut s3 = EditSession::begin(&snap(10, 3, "原文本内容在这里", true, false), "原文本内容在这里", t0).unwrap();
        // Large rewrite aborts
        assert_eq!(
            s3.poll(Some(&snap(10, 3, "改", true, false)), t0 + Duration::from_secs(1)),
            PollOutcome::Abort
        );

        // Hard 40s cap stops even if user keeps editing past 39s
        let mut s4 = EditSession::begin(&snap(10, 4, "测试连续修改", true, false), "测试连续修改", t0).unwrap();
        assert_eq!(
            s4.poll(Some(&snap(10, 4, "测试连续改写", true, false)), t0 + Duration::from_secs(35)),
            PollOutcome::Continue
        );
        assert_eq!(
            s4.poll(Some(&snap(10, 4, "测试连续改写中", true, false)), t0 + Duration::from_secs(40)),
            PollOutcome::Finish(Some("测试连续改写中".to_string()))
        );
    }

    #[test]
    fn chinese_filter_extracts_homophones_and_proper_terms_while_blocking_noise() {
        // 1. Single-char CJK homophone expands into safe 2-char phrase
        let c1 = extract_external_corrections("我正在使用时英输入法", "我正在使用时音输入法", "我正在使用时英输入法");
        assert_eq!(c1.len(), 1);
        assert_eq!(c1[0].wrong, "时英");
        assert_eq!(c1[0].right, "时音");
        assert!(c1[0].auto_approve_eligible);

        // 2. Multi-char CJK homophone -> auto-approve eligible
        let c2 = extract_external_corrections("刚才接口保措了", "刚才接口报错了", "刚才接口保措了");
        assert_eq!(c2.len(), 1);
        assert_eq!(c2[0].wrong, "保措");
        assert_eq!(c2[0].right, "报错");
        assert!(c2[0].auto_approve_eligible);

        // 3. Chinese transliteration -> English proper noun
        let c3 = extract_external_corrections("用克劳德辅助", "用Claude辅助", "用克劳德辅助");
        assert_eq!(c3.len(), 1);
        assert_eq!(c3[0].wrong, "克劳德");
        assert_eq!(c3[0].right, "Claude");
        assert!(c3[0].auto_approve_eligible);

        // 4. Lowercase tech term -> capitalized proper noun
        let c4 = extract_external_corrections("我用react写页面", "我用React写页面", "我用react写页面");
        assert_eq!(c4.len(), 1);
        assert_eq!(c4[0].wrong, "react");
        assert_eq!(c4[0].right, "React");
        assert!(c4[0].auto_approve_eligible);

        // 5. Rejects numeric/temporal/option intent swaps
        assert!(extract_external_corrections("下午3点开会", "下午4点开会", "下午3点开会").is_empty());
        assert!(extract_external_corrections("看方案一就行", "看方案二就行", "看方案一就行").is_empty());
        assert!(extract_external_corrections("今天去开会", "明天去开会", "今天去开会").is_empty());

        // 6. Rejects edits touching existing user prefix outside dictated span
        assert!(extract_external_corrections("旧前缀 新内容", "改前缀 新内容", "新内容").is_empty());

        // 7. Non-homophone 2-char swap stays manual confirmation only
        let c7 = extract_external_corrections("需要接口调整", "需要界面微调", "需要接口调整");
        assert_eq!(c7.len(), 1);
        assert!(!c7[0].auto_approve_eligible);
    }

    #[test]
    fn edit_learning_service_invalidate_increments_generation() {
        let svc = EditLearningService::new();
        assert_eq!(svc.generation.load(Ordering::SeqCst), 0);
        svc.invalidate();
        assert_eq!(svc.generation.load(Ordering::SeqCst), 1);
        svc.invalidate();
        assert_eq!(svc.generation.load(Ordering::SeqCst), 2);
    }
}
