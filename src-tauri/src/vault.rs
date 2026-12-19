pub use crate::domain::{ConversionLogEntry, RecordScope, StoredLogEntry, VaultStatus};
pub use crate::infra::sealed_repo::{
    encrypt_envelope, is_vault_initialized, load_public_key_if_initialized,
};
use crate::infra::sealed_repo::{meta_path, SealedRepository, VaultKeyring};
#[cfg(test)]
use crate::infra::sealed_repo::{
    encrypt_and_remove_wav, load_public_key_bytes, validate_pin, AUDIO_MAGIC,
};
use chrono::Local;
use rand::rngs::OsRng;
use rand::RngCore;
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct VaultManager {
    keyring: VaultKeyring,
}

pub fn summaries_dir(logs_dir: &Path) -> PathBuf {
    logs_dir.join("summaries")
}

pub fn scoped_logs_dir(logs_dir: &Path, scope: RecordScope) -> PathBuf {
    SealedRepository::scoped_dir(logs_dir, scope)
}

#[allow(dead_code)]
pub fn scoped_summaries_dir(logs_dir: &Path, scope: RecordScope) -> PathBuf {
    summaries_dir(&scoped_logs_dir(logs_dir, scope))
}

fn validate_date_str(date: &str) -> Result<&str, String> {
    let trimmed = date.trim();
    if trimmed.len() != 10
        || !trimmed
            .bytes()
            .enumerate()
            .all(|(idx, b)| match idx {
                4 | 7 => b == b'-',
                _ => b.is_ascii_digit(),
            })
    {
        return Err("日期格式无效，应为 YYYY-MM-DD".to_string());
    }
    Ok(trimmed)
}

fn is_valid_date_stem(stem: &str) -> bool {
    validate_date_str(stem).is_ok()
}

fn make_entry_id(date: &str, time: &str) -> String {
    let compact_time: String = time.chars().filter(|c| c.is_ascii_digit()).collect();
    let mut suffix = [0u8; 3];
    OsRng.fill_bytes(&mut suffix);
    format!(
        "{}_{}_{:02x}{:02x}{:02x}",
        date.replace('-', ""),
        compact_time,
        suffix[0],
        suffix[1],
        suffix[2]
    )
}

fn entry_from_conversion(entry: &ConversionLogEntry) -> StoredLogEntry {
    let now = Local::now();
    let date = now.format("%Y-%m-%d").to_string();
    let time = now.format("%H:%M:%S").to_string();
    StoredLogEntry {
        id: make_entry_id(&date, &time),
        date,
        time,
        mode_label: entry.mode_label.clone(),
        template_label: entry.template_label.clone(),
        model: entry.model.clone(),
        duration_ms: entry.duration_ms,
        raw_text: entry.raw_text.clone(),
        polished_text: entry.polished_text.clone(),
        delivery_status: entry.delivery_status.clone(),
        app_context: entry.app_context.clone(),
        edited: false,
    }
}

pub fn parse_legacy_markdown_log(date: &str, content: &str) -> Vec<StoredLogEntry> {
    let mut out = Vec::new();
    let mut blocks: Vec<String> = Vec::new();
    let mut current = String::new();

    for line in content.lines() {
        if line.starts_with("## ") {
            if !current.trim().is_empty() {
                blocks.push(std::mem::take(&mut current));
            }
            current.push_str(line);
            current.push('\n');
        } else if !current.is_empty() {
            if line.trim() == "---" {
                blocks.push(std::mem::take(&mut current));
            } else {
                current.push_str(line);
                current.push('\n');
            }
        }
    }
    if !current.trim().is_empty() {
        blocks.push(current);
    }

    for (idx, block) in blocks.into_iter().enumerate() {
        let mut lines = block.lines();
        let Some(header) = lines.next() else {
            continue;
        };
        let rest_header = header.trim_start_matches("## ").trim();
        let (time_part, meta_part) = match rest_header.split_once(" · ") {
            Some((t, m)) => (t.trim().to_string(), m.trim()),
            None => (rest_header.chars().take(8).collect(), ""),
        };

        let (mode_label, template_label, model, duration_ms) =
            if let Some((mode_str, paren)) = meta_part.split_once('(') {
                let inner = paren.trim_end_matches(')').trim();
                let parts: Vec<&str> = inner.split(" · ").map(|s| s.trim()).collect();
                let tmpl = parts.first().copied().unwrap_or("").to_string();
                let mdl = parts.get(1).copied().unwrap_or("").to_string();
                let dur = parts.get(2).and_then(|d| {
                    d.trim_end_matches("ms").trim().parse::<u64>().ok()
                });
                (mode_str.trim().to_string(), tmpl, mdl, dur)
            } else {
                (meta_part.to_string(), String::new(), String::new(), None)
            };

        let mut raw_text = String::new();
        let mut polished_lines: Vec<String> = Vec::new();
        let mut delivery_status = String::new();
        let mut app_context = String::new();
        let mut in_polished = false;

        for line in lines {
            if let Some(val) = line.strip_prefix("- **原始转写**：") {
                in_polished = false;
                raw_text = val.trim().to_string();
            } else if let Some(val) = line.strip_prefix("- **整理结果**：") {
                in_polished = true;
                polished_lines.push(val.trim_end().to_string());
            } else if let Some(val) = line.strip_prefix("- **应用上下文**：") {
                in_polished = false;
                app_context = val.trim().to_string();
            } else if let Some(val) = line.strip_prefix("- **状态**：") {
                in_polished = false;
                delivery_status = val.trim().to_string();
            } else if in_polished {
                polished_lines.push(line.strip_prefix("  ").unwrap_or(line).trim_end().to_string());
            }
        }

        let polished_text = polished_lines.join("\n").trim().to_string();
        if raw_text.is_empty() && polished_text.is_empty() {
            continue;
        }

        let compact_time: String = time_part.chars().filter(|c| c.is_ascii_digit()).collect();
        out.push(StoredLogEntry {
            id: format!("{}_{}_{}", date.replace('-', ""), compact_time, idx),
            date: date.to_string(),
            time: time_part,
            mode_label,
            template_label,
            model,
            duration_ms,
            raw_text,
            polished_text,
            delivery_status,
            app_context,
            edited: false,
        });
    }

    out
}

fn count_utterances_in_dir(target_dir: &Path, date: &str) -> usize {
    let mut count = 0usize;
    let shionlog_path = target_dir.join(format!("{date}.shionlog"));
    if shionlog_path.is_file() {
        if let Ok(raw) = fs::read_to_string(&shionlog_path) {
            count += raw.lines().filter(|line| !line.trim().is_empty()).count();
        }
    }
    let md_path = target_dir.join(format!("{date}.md"));
    if md_path.is_file() {
        if let Ok(md_raw) = fs::read_to_string(&md_path) {
            count += parse_legacy_markdown_log(date, &md_raw).len();
        }
    }
    count
}

/// Counts utterances recorded on `date` (`YYYY-MM-DD`) across local, cloud,
/// and legacy root logs without decrypting any `.shionlog` envelope (zero-PII).
pub fn count_utterances_for_date(logs_dir: &Path, date: &str) -> usize {
    let Ok(valid_date) = validate_date_str(date) else {
        return 0;
    };
    let local_dir = scoped_logs_dir(logs_dir, RecordScope::Local);
    let cloud_dir = scoped_logs_dir(logs_dir, RecordScope::Cloud);
    count_utterances_in_dir(&local_dir, valid_date)
        + count_utterances_in_dir(&cloud_dir, valid_date)
        + count_utterances_in_dir(logs_dir, valid_date)
}

pub fn count_today_utterances(logs_dir: &Path) -> usize {
    let today = Local::now().format("%Y-%m-%d").to_string();
    count_utterances_for_date(logs_dir, &today)
}

pub fn format_day_markdown(date: &str, entries: &[StoredLogEntry]) -> String {
    if entries.is_empty() {
        return format!("# ShionType 语音转换日志 ({date})\n");
    }
    let mut out = format!("# ShionType 语音转换日志 ({date})\n\n");
    for e in entries {
        let timing = e
            .duration_ms
            .map(|ms| format!("{ms} ms"))
            .unwrap_or_else(|| "-".to_string());
        let app_line = if e.app_context.trim().is_empty() {
            String::new()
        } else {
            format!("- **应用上下文**：{}\n", e.app_context.replace('\n', " "))
        };
        out.push_str(&format!(
            "## {} · {} ({} · {} · {})\n- **原始转写**：{}\n- **整理结果**：{}\n{app_line}- **状态**：{}\n\n---\n",
            e.time,
            e.mode_label,
            e.template_label,
            e.model,
            timing,
            e.raw_text.replace('\n', " "),
            e.polished_text.replace('\n', "  \n  "),
            e.delivery_status
        ));
    }
    out
}

impl VaultManager {
    pub fn new() -> Self {
        Self {
            keyring: VaultKeyring::new(),
        }
    }

    pub fn is_unlocked(&self) -> bool {
        self.keyring.is_unlocked()
    }

    pub fn status(&mut self, logs_dir: &Path) -> VaultStatus {
        self.keyring.status(logs_dir)
    }

    pub fn lock(&mut self) {
        self.keyring.lock();
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn setup_pin(
        &mut self,
        logs_dir: &Path,
        pin: &str,
        confirm_pin: &str,
    ) -> Result<VaultStatus, String> {
        self.setup_pin_with_hook(logs_dir, pin, confirm_pin, |_| Ok(()))
    }

    pub fn setup_pin_with_hook<F>(
        &mut self,
        logs_dir: &Path,
        pin: &str,
        confirm_pin: &str,
        migrate_extra: F,
    ) -> Result<VaultStatus, String>
    where
        F: FnOnce(&[u8; 32]) -> Result<(), String>,
    {
        self.keyring
            .setup_pin_with_migration(logs_dir, pin, confirm_pin, |pk| {
                migrate_all_plaintext_logs(logs_dir, pk)?;
                migrate_extra(pk)
            })
    }

    pub fn unlock(&mut self, logs_dir: &Path, pin: &str) -> Result<VaultStatus, String> {
        self.keyring.unlock(logs_dir, pin)
    }

    pub fn change_pin(
        &mut self,
        logs_dir: &Path,
        old_pin: &str,
        new_pin: &str,
        confirm_pin: &str,
    ) -> Result<VaultStatus, String> {
        self.keyring
            .change_pin(logs_dir, old_pin, new_pin, confirm_pin)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn reset_and_wipe(&mut self, logs_dir: &Path) -> Result<VaultStatus, String> {
        self.reset_and_wipe_all(logs_dir, None)
    }

    pub fn reset_and_wipe_all(
        &mut self,
        logs_dir: &Path,
        meetings_dir: Option<&Path>,
    ) -> Result<VaultStatus, String> {
        self.keyring.clear_lockout_and_lock();

        let _ = fs::remove_file(meta_path(logs_dir));
        for dir in [
            logs_dir.to_path_buf(),
            scoped_logs_dir(logs_dir, RecordScope::Local),
            scoped_logs_dir(logs_dir, RecordScope::Cloud),
        ] {
            if let Ok(read_dir) = fs::read_dir(&dir) {
                for entry in read_dir.flatten() {
                    let p = entry.path();
                    if p.is_file() {
                        let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
                        if ext.eq_ignore_ascii_case("shionlog") || ext.eq_ignore_ascii_case("md") {
                            let _ = fs::remove_file(&p);
                        }
                    }
                }
            }
            let sum_dir = summaries_dir(&dir);
            if sum_dir.is_dir() {
                let _ = fs::remove_dir_all(&sum_dir);
            }
            for mem_name in ["personal_memory.shionmem", "personal_memory.json"] {
                let p = dir.join(mem_name);
                if p.is_file() {
                    let _ = fs::remove_file(p);
                }
            }
        }
        if let Some(m_dir) = meetings_dir {
            if m_dir.is_dir() {
                let _ = fs::remove_dir_all(m_dir);
                let _ = fs::create_dir_all(m_dir);
            }
        }

        Ok(self.status(logs_dir))
    }

    pub fn require_unlocked(&self, logs_dir: &Path) -> Result<(), String> {
        self.keyring.require_unlocked(logs_dir)
    }

    pub fn decrypt_for_vault(&self, logs_dir: &Path, envelope_line: &str) -> Result<Vec<u8>, String> {
        self.keyring.decrypt_envelope(logs_dir, envelope_line)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn decrypt_audio_file(&self, logs_dir: &Path, src_path: &Path) -> Result<Vec<u8>, String> {
        self.keyring.decrypt_audio_file(logs_dir, src_path)
    }

    #[allow(dead_code)]
    pub fn list_log_dates(&self, logs_dir: &Path) -> Result<Vec<String>, String> {
        if is_vault_initialized(logs_dir) && !self.keyring.is_unlocked() {
            return Err("隐私锁未解锁，无法读取日期列表".to_string());
        }
        let mut dates = BTreeSet::new();
        collect_dates_from_dir(logs_dir, &mut dates);
        Ok(dates.into_iter().rev().collect())
    }

    pub fn list_log_dates_scoped(
        &self,
        logs_dir: &Path,
        scope: RecordScope,
    ) -> Result<Vec<String>, String> {
        self.require_unlocked(logs_dir)?;
        let mut dates = BTreeSet::new();
        let scoped = scoped_logs_dir(logs_dir, scope);
        collect_dates_from_dir(&scoped, &mut dates);
        if scope == RecordScope::Local {
            collect_dates_from_dir(logs_dir, &mut dates);
        }
        Ok(dates.into_iter().rev().collect())
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn read_day_entries(
        &self,
        logs_dir: &Path,
        date: &str,
    ) -> Result<Vec<StoredLogEntry>, String> {
        let date = validate_date_str(date)?;
        self.require_unlocked(logs_dir)?;
        self.read_day_entries_from_dir(logs_dir, logs_dir, date)
    }

    pub fn read_day_entries_scoped(
        &self,
        logs_dir: &Path,
        scope: RecordScope,
        date: &str,
    ) -> Result<Vec<StoredLogEntry>, String> {
        let date = validate_date_str(date)?;
        self.require_unlocked(logs_dir)?;
        let mut out = Vec::new();
        if scope == RecordScope::Local {
            out.extend(self.read_day_entries_from_dir(logs_dir, logs_dir, date)?);
        }
        let scoped = scoped_logs_dir(logs_dir, scope);
        out.extend(self.read_day_entries_from_dir(logs_dir, &scoped, date)?);
        Ok(out)
    }

    fn read_day_entries_from_dir(
        &self,
        vault_root_dir: &Path,
        target_dir: &Path,
        date: &str,
    ) -> Result<Vec<StoredLogEntry>, String> {
        let repo = SealedRepository::new(vault_root_dir);
        let shionlog_path = target_dir.join(format!("{date}.shionlog"));
        let mut out: Vec<StoredLogEntry> = repo.read_jsonl(&self.keyring, &shionlog_path)?;

        let md_path = target_dir.join(format!("{date}.md"));
        if md_path.is_file() {
            if let Ok(md_raw) = fs::read_to_string(&md_path) {
                out.extend(parse_legacy_markdown_log(date, &md_raw));
            }
        }

        Ok(out)
    }

    #[allow(dead_code)]
    pub fn load_summary_decrypted(
        &self,
        logs_dir: &Path,
        date: &str,
    ) -> Result<Option<Vec<u8>>, String> {
        let date = validate_date_str(date)?;
        self.require_unlocked(logs_dir)?;
        self.load_summary_from_dir(logs_dir, logs_dir, date)
    }

    pub fn load_summary_decrypted_scoped(
        &self,
        logs_dir: &Path,
        scope: RecordScope,
        date: &str,
    ) -> Result<Option<Vec<u8>>, String> {
        let date = validate_date_str(date)?;
        self.require_unlocked(logs_dir)?;
        let scoped = scoped_logs_dir(logs_dir, scope);
        if let Some(bytes) = self.load_summary_from_dir(logs_dir, &scoped, date)? {
            return Ok(Some(bytes));
        }
        if scope == RecordScope::Local {
            return self.load_summary_from_dir(logs_dir, logs_dir, date);
        }
        Ok(None)
    }

    fn load_summary_from_dir(
        &self,
        vault_root_dir: &Path,
        target_dir: &Path,
        date: &str,
    ) -> Result<Option<Vec<u8>>, String> {
        let sum_dir = summaries_dir(target_dir);
        let stsum = sum_dir.join(format!("{date}.stsum"));
        let plain = sum_dir.join(format!("{date}.json"));
        SealedRepository::new(vault_root_dir).load_blob(&self.keyring, &stsum, &plain)
    }

    pub fn update_day_entry_scoped(
        &self,
        vault_root_dir: &Path,
        scope: RecordScope,
        date: &str,
        entry_id: &str,
        new_polished_text: &str,
    ) -> Result<(StoredLogEntry, StoredLogEntry), String> {
        let date = validate_date_str(date)?;
        self.require_unlocked(vault_root_dir)?;

        let repo = SealedRepository::new(vault_root_dir);
        for dir in SealedRepository::candidate_dirs_scoped_first(vault_root_dir, scope) {
            let shionlog_path = dir.join(format!("{date}.shionlog"));
            if shionlog_path.is_file() {
                let mut items: Vec<StoredLogEntry> =
                    repo.read_jsonl(&self.keyring, &shionlog_path)?;
                if let Some(pos) = items.iter().position(|e| e.id == entry_id) {
                    let before = items[pos].clone();
                    items[pos].polished_text = new_polished_text.to_string();
                    items[pos].edited = true;
                    let updated = items[pos].clone();
                    repo.rewrite_jsonl(&shionlog_path, &items)?;
                    return Ok((before, updated));
                }
            }

            let md_path = dir.join(format!("{date}.md"));
            if md_path.is_file() {
                let raw = fs::read_to_string(&md_path)
                    .map_err(|e| format!("读取日志文件失败: {e}"))?;
                let mut items = parse_legacy_markdown_log(date, &raw);
                if let Some(pos) = items.iter().position(|e| e.id == entry_id) {
                    let before = items[pos].clone();
                    items[pos].polished_text = new_polished_text.to_string();
                    items[pos].edited = true;
                    let updated = items[pos].clone();
                    let formatted = format_day_markdown(date, &items);
                    fs::write(&md_path, formatted)
                        .map_err(|e| format!("写入更新日志文件失败: {e}"))?;
                    return Ok((before, updated));
                }
            }
        }

        Err(format!("未找到日期 {date} 下对应的记录 ({entry_id})"))
    }

    pub fn load_memory_decrypted_scoped(
        &self,
        vault_root_dir: &Path,
        scope: RecordScope,
    ) -> Result<Option<Vec<u8>>, String> {
        let scoped = scoped_logs_dir(vault_root_dir, scope);
        let enc_path = scoped.join("personal_memory.shionmem");
        let plain_path = scoped.join("personal_memory.json");
        SealedRepository::new(vault_root_dir).load_blob(&self.keyring, &enc_path, &plain_path)
    }
}

fn collect_dates_from_dir(dir: &Path, dates: &mut BTreeSet<String>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for item in entries.flatten() {
            let path = item.path();
            if !path.is_file() {
                continue;
            }
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            if !ext.eq_ignore_ascii_case("shionlog") && !ext.eq_ignore_ascii_case("md") {
                continue;
            }
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if is_valid_date_stem(stem) {
                    dates.insert(stem.to_string());
                }
            }
        }
    }
}

pub fn migrate_all_plaintext_logs(logs_dir: &Path, public_key: &[u8; 32]) -> Result<(), String> {
    migrate_plaintext_dir_to_vault(logs_dir, public_key)?;
    let local_dir = scoped_logs_dir(logs_dir, RecordScope::Local);
    if local_dir.is_dir() {
        migrate_plaintext_dir_to_vault(&local_dir, public_key)?;
    }
    let cloud_dir = scoped_logs_dir(logs_dir, RecordScope::Cloud);
    if cloud_dir.is_dir() {
        migrate_plaintext_dir_to_vault(&cloud_dir, public_key)?;
    }
    Ok(())
}

fn migrate_plaintext_dir_to_vault(logs_dir: &Path, public_key: &[u8; 32]) -> Result<(), String> {
    if let Ok(entries) = fs::read_dir(logs_dir) {
        for item in entries.flatten() {
            let path = item.path();
            if !path.is_file() {
                continue;
            }
            if path.extension().and_then(|s| s.to_str()) != Some("md") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !is_valid_date_stem(stem) {
                continue;
            }
            let raw = fs::read_to_string(&path).unwrap_or_default();
            let parsed = parse_legacy_markdown_log(stem, &raw);
            if !parsed.is_empty() {
                let shionlog_path = logs_dir.join(format!("{stem}.shionlog"));
                let mut file = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&shionlog_path)
                    .map_err(|e| format!("写入迁移加密日志失败: {e}"))?;
                for entry in &parsed {
                    let pt = serde_json::to_vec(entry)
                        .map_err(|e| format!("序列化迁移记录失败: {e}"))?;
                    let env = encrypt_envelope(public_key, &pt)?;
                    writeln!(file, "{env}")
                        .map_err(|e| format!("写入迁移密文行失败: {e}"))?;
                }
            }
            let _ = fs::remove_file(&path);
        }
    }

    let sum_dir = summaries_dir(logs_dir);
    if sum_dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&sum_dir) {
            for item in entries.flatten() {
                let path = item.path();
                if !path.is_file() {
                    continue;
                }
                if path.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if !is_valid_date_stem(stem) {
                    continue;
                }
                let target = sum_dir.join(format!("{stem}.stsum"));
                SealedRepository::migrate_plain_blob(public_key, &path, &target)?;
            }
        }
    }

    SealedRepository::migrate_plain_blob(
        public_key,
        &logs_dir.join("personal_memory.json"),
        &logs_dir.join("personal_memory.shionmem"),
    )
}

pub fn save_memory_encrypted_or_plain_scoped(
    vault_root_dir: &Path,
    scope: RecordScope,
    json_bytes: &[u8],
) -> Result<(), String> {
    let target_dir = scoped_logs_dir(vault_root_dir, scope);
    let enc_path = target_dir.join("personal_memory.shionmem");
    let plain_path = target_dir.join("personal_memory.json");
    SealedRepository::new(vault_root_dir).save_blob(&enc_path, &plain_path, json_bytes)?;
    Ok(())
}

fn append_plain_daily_markdown_log(
    logs_dir: &Path,
    entry: &ConversionLogEntry,
) -> Result<PathBuf, String> {
    fs::create_dir_all(logs_dir).map_err(|e| format!("create logs dir failed: {e}"))?;
    let date_str = Local::now().format("%Y-%m-%d").to_string();
    let time_str = Local::now().format("%H:%M:%S").to_string();
    let file_path = logs_dir.join(format!("{date_str}.md"));

    let needs_header = match fs::metadata(&file_path) {
        Ok(meta) => meta.len() == 0,
        Err(_) => true,
    };

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file_path)
        .map_err(|e| format!("open daily log file failed: {e}"))?;

    if needs_header {
        writeln!(file, "# ShionType 语音转换日志 ({date_str})\n")
            .map_err(|e| format!("write daily log header failed: {e}"))?;
    }

    let timing = entry
        .duration_ms
        .map(|ms| format!("{ms} ms"))
        .unwrap_or_else(|| "-".to_string());

    let app_line = if entry.app_context.trim().is_empty() {
        String::new()
    } else {
        format!("- **应用上下文**：{}\n", entry.app_context.replace('\n', " "))
    };

    writeln!(
        file,
        "## {time_str} · {} ({} · {} · {})\n- **原始转写**：{}\n- **整理结果**：{}\n{app_line}- **状态**：{}\n\n---",
        entry.mode_label,
        entry.template_label,
        entry.model,
        timing,
        entry.raw_text.replace('\n', " "),
        entry.polished_text.replace('\n', "  \n  "),
        entry.delivery_status
    )
    .map_err(|e| format!("write daily log entry failed: {e}"))?;

    Ok(file_path)
}

/// Appends a conversion entry to encrypted `.shionlog` if vault is initialized (without needing unlock),
/// or falls back to daily Markdown logs before vault setup.
#[cfg_attr(not(test), allow(dead_code))]
pub fn append_encrypted_or_plain_log(
    logs_dir: &Path,
    entry: &ConversionLogEntry,
) -> Result<(PathBuf, StoredLogEntry), String> {
    append_encrypted_or_plain_log_to_dir(logs_dir, logs_dir, entry)
}

pub fn append_encrypted_or_plain_log_scoped(
    vault_root_dir: &Path,
    scope: RecordScope,
    entry: &ConversionLogEntry,
) -> Result<(PathBuf, StoredLogEntry), String> {
    let target_dir = scoped_logs_dir(vault_root_dir, scope);
    append_encrypted_or_plain_log_to_dir(vault_root_dir, &target_dir, entry)
}

fn append_encrypted_or_plain_log_to_dir(
    vault_root_dir: &Path,
    target_dir: &Path,
    entry: &ConversionLogEntry,
) -> Result<(PathBuf, StoredLogEntry), String> {
    let stored = entry_from_conversion(entry);
    let file_path = target_dir.join(format!("{}.shionlog", stored.date));
    if SealedRepository::new(vault_root_dir).append_jsonl(&file_path, &stored)? {
        return Ok((file_path, stored));
    }

    let path = append_plain_daily_markdown_log(target_dir, entry)?;
    Ok((path, stored))
}

#[allow(dead_code)]
pub fn save_summary_encrypted_or_plain(
    logs_dir: &Path,
    date: &str,
    json_bytes: &[u8],
) -> Result<(), String> {
    save_summary_encrypted_or_plain_to_dir(logs_dir, logs_dir, date, json_bytes)
}

pub fn save_summary_encrypted_or_plain_scoped(
    vault_root_dir: &Path,
    scope: RecordScope,
    date: &str,
    json_bytes: &[u8],
) -> Result<(), String> {
    let target_dir = scoped_logs_dir(vault_root_dir, scope);
    save_summary_encrypted_or_plain_to_dir(vault_root_dir, &target_dir, date, json_bytes)
}

fn save_summary_encrypted_or_plain_to_dir(
    vault_root_dir: &Path,
    target_dir: &Path,
    date: &str,
    json_bytes: &[u8],
) -> Result<(), String> {
    let date = validate_date_str(date)?;
    let sum_dir = summaries_dir(target_dir);
    let stsum = sum_dir.join(format!("{date}.stsum"));
    let plain = sum_dir.join(format!("{date}.json"));
    SealedRepository::new(vault_root_dir).save_blob(&stsum, &plain, json_bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "shion_type_vault_test_{name}_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn pin_validation_enforces_six_char_uppercase_mixed() {
        assert_eq!(validate_pin(" a1b2c3 ").unwrap(), "A1B2C3");
        assert!(validate_pin("123456").is_err(), "digits only should fail");
        assert!(validate_pin("ABCDEF").is_err(), "letters only should fail");
        assert!(validate_pin("A1B2C").is_err(), "too short should fail");
        assert!(validate_pin("A1B2C3D").is_err(), "too long should fail");
        assert!(validate_pin("A1B2-3").is_err(), "symbols should fail");
    }

    #[test]
    fn vault_setup_append_while_locked_and_unlock_round_trip() {
        let dir = temp_dir("roundtrip");
        let mut mgr = VaultManager::new();
        let st = mgr.setup_pin(&dir, "ab12cd", "AB12CD").unwrap();
        assert!(st.initialized);
        assert!(st.unlocked);

        // Lock memory and append new log while locked (must succeed via public key).
        mgr.lock();
        assert!(!mgr.is_unlocked());

        let entry = ConversionLogEntry {
            mode_label: "极速模式".to_string(),
            template_label: "极速去噪".to_string(),
            model: "Qwen3.5-4B".to_string(),
            duration_ms: Some(320),
            raw_text: "测试原始语音".to_string(),
            polished_text: "测试整理后的文本。".to_string(),
            delivery_status: "选区覆盖".to_string(),
            app_context: String::new(),
        };
        let (path, stored) = append_encrypted_or_plain_log(&dir, &entry).unwrap();
        assert_eq!(path.extension().and_then(|s| s.to_str()), Some("shionlog"));
        let disk_raw = fs::read_to_string(&path).unwrap();
        assert!(!disk_raw.contains("测试原始语音"));

        assert!(mgr.read_day_entries(&dir, &stored.date).is_err());

        mgr.unlock(&dir, "AB12CD").unwrap();
        let read_back = mgr.read_day_entries(&dir, &stored.date).unwrap();
        assert_eq!(read_back.len(), 1);
        assert_eq!(read_back[0].polished_text, "测试整理后的文本。");

        // Change PIN preserves existing encrypted data.
        mgr.change_pin(&dir, "AB12CD", "99ZZ11", "99zz11").unwrap();
        mgr.lock();
        assert!(mgr.unlock(&dir, "AB12CD").is_err());
        mgr.unlock(&dir, "99ZZ11").unwrap();
        let read_again = mgr.read_day_entries(&dir, &stored.date).unwrap();
        assert_eq!(read_again.len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn vault_lockout_after_five_failures_and_wipe_reset() {
        let dir = temp_dir("lockout");
        let mut mgr = VaultManager::new();
        mgr.setup_pin(&dir, "1A2B3C", "1A2B3C").unwrap();
        mgr.lock();

        for i in 0..5 {
            let err = mgr.unlock(&dir, "9Z9Z9Z").unwrap_err();
            if i == 4 {
                assert!(err.contains("等待 30 秒"));
            }
        }
        assert!(mgr.status(&dir).locked_out_sec > 0);
        // Even correct PIN is rejected during cooldown.
        assert!(mgr.unlock(&dir, "1A2B3C").is_err());

        let reset_st = mgr.reset_and_wipe(&dir).unwrap();
        assert!(!reset_st.initialized);
        assert!(!reset_st.unlocked);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_markdown_migrates_into_shionlog_and_removes_plaintext() {
        let dir = temp_dir("migrate");
        let md_path = dir.join("2026-12-10.md");
        fs::write(
            &md_path,
            "# ShionType 语音转换日志 (2026-12-10)\n\n\
            ## 09:15:30 · 极速模式 (极速去噪 · Qwen3.5-4B · 420 ms)\n\
            - **原始转写**：发货仓今天开始盘点\n\
            - **整理结果**：发货仓今天开始盘点，  \n  注意复核高周转货位。\n\
            - **状态**：对话框内选区覆盖\n\n---\n",
        )
        .unwrap();

        let mut mgr = VaultManager::new();
        mgr.setup_pin(&dir, "XY1234", "XY1234").unwrap();
        assert!(!md_path.exists());
        assert!(dir.join("2026-12-10.shionlog").is_file());

        let entries = mgr.read_day_entries(&dir, "2026-12-10").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].time, "09:15:30");
        assert!(entries[0].polished_text.contains("注意复核高周转货位。"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scoped_local_and_cloud_logs_are_physically_isolated_and_pin_protected() {
        let dir = temp_dir("scoped_iso");
        let mut mgr = VaultManager::new();
        mgr.setup_pin(&dir, "AB12CD", "AB12CD").unwrap();

        let local_entry = ConversionLogEntry {
            mode_label: "本地整理".to_string(),
            template_label: "极速去噪".to_string(),
            model: "Qwen3.5-4B".to_string(),
            duration_ms: Some(180),
            raw_text: "本地私密日记内容".to_string(),
            polished_text: "本地私密日记内容。".to_string(),
            delivery_status: "已粘贴".to_string(),
            app_context: String::new(),
        };
        let cloud_entry = ConversionLogEntry {
            mode_label: "云端整理".to_string(),
            template_label: "邮件语气".to_string(),
            model: "deepseek-chat".to_string(),
            duration_ms: Some(420),
            raw_text: "云端邮件草稿".to_string(),
            polished_text: "云端邮件草稿。".to_string(),
            delivery_status: "已粘贴".to_string(),
            app_context: String::new(),
        };

        let (local_path, stored_l) = append_encrypted_or_plain_log_scoped(
            &dir,
            RecordScope::Local,
            &local_entry,
        )
        .unwrap();
        let (cloud_path, stored_c) = append_encrypted_or_plain_log_scoped(
            &dir,
            RecordScope::Cloud,
            &cloud_entry,
        )
        .unwrap();

        assert!(local_path.starts_with(dir.join("local")));
        assert!(cloud_path.starts_with(dir.join("cloud")));

        let local_read = mgr
            .read_day_entries_scoped(&dir, RecordScope::Local, &stored_l.date)
            .unwrap();
        let cloud_read = mgr
            .read_day_entries_scoped(&dir, RecordScope::Cloud, &stored_c.date)
            .unwrap();
        assert_eq!(local_read.len(), 1);
        assert_eq!(local_read[0].polished_text, "本地私密日记内容。");
        assert_eq!(cloud_read.len(), 1);
        assert_eq!(cloud_read[0].polished_text, "云端邮件草稿。");

        // Legacy root entry must stay visible only in Local scope, never Cloud scope.
        let legacy_date = "2026-12-01";
        fs::write(
            dir.join(format!("{legacy_date}.shionlog")),
            encrypt_envelope(
                &load_public_key_bytes(&dir).unwrap(),
                &serde_json::to_vec(&StoredLogEntry {
                    id: "legacy_1".to_string(),
                    date: legacy_date.to_string(),
                    time: "10:00:00".to_string(),
                    mode_label: "旧版".to_string(),
                    template_label: "默认".to_string(),
                    model: "Qwen3.5".to_string(),
                    duration_ms: Some(100),
                    raw_text: "legacy".to_string(),
                    polished_text: "legacy local".to_string(),
                    delivery_status: "ok".to_string(),
                    app_context: String::new(),
                    edited: false,
                })
                .unwrap(),
            )
            .unwrap()
                + "\n",
        )
        .unwrap();
        let local_dates = mgr
            .list_log_dates_scoped(&dir, RecordScope::Local)
            .unwrap();
        let cloud_dates = mgr
            .list_log_dates_scoped(&dir, RecordScope::Cloud)
            .unwrap();
        assert!(local_dates.contains(&legacy_date.to_string()));
        assert!(!cloud_dates.contains(&legacy_date.to_string()));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn shionwav_stream_encrypt_decrypt_round_trip_and_tamper_detection() {
        let dir = temp_dir("shionwav_crypto");
        let logs_dir = dir.join("logs");
        fs::create_dir_all(&logs_dir).unwrap();

        let mut mgr = VaultManager::new();
        mgr.setup_pin(&logs_dir, "A1B2C3", "A1B2C3").unwrap();
        let pk = load_public_key_if_initialized(&logs_dir).unwrap().unwrap();

        // 1. Multi-chunk (> 1 MiB) WAV-like payload
        let src_wav = dir.join("mic.wav");
        let dst_enc = dir.join("mic.shionwav");
        let mut payload = Vec::with_capacity(1_250_000);
        payload.extend_from_slice(b"RIFF\x00\x00\x00\x00WAVEfmt ");
        for i in 0..(1_250_000 - 16) {
            payload.push((i % 251) as u8);
        }
        fs::write(&src_wav, &payload).unwrap();

        encrypt_and_remove_wav(&pk, &src_wav, &dst_enc).unwrap();
        assert!(!src_wav.exists());
        assert!(dst_enc.is_file());

        let cipher_disk = fs::read(&dst_enc).unwrap();
        assert!(cipher_disk.starts_with(AUDIO_MAGIC));
        assert!(!cipher_disk.windows(4).any(|w| w == b"RIFF"));

        let decrypted = mgr.decrypt_audio_file(&logs_dir, &dst_enc).unwrap();
        assert_eq!(decrypted, payload);

        // 2. Empty 0-byte audio edge case
        let empty_wav = dir.join("empty.wav");
        let empty_enc = dir.join("empty.shionwav");
        fs::write(&empty_wav, b"").unwrap();
        encrypt_and_remove_wav(&pk, &empty_wav, &empty_enc).unwrap();
        assert!(!empty_wav.exists());
        assert!(mgr.decrypt_audio_file(&logs_dir, &empty_enc).unwrap().is_empty());

        // 3. Bit-flip tamper detection
        let mut tampered = cipher_disk.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        let tampered_path = dir.join("tampered.shionwav");
        fs::write(&tampered_path, &tampered).unwrap();
        assert!(mgr.decrypt_audio_file(&logs_dir, &tampered_path).is_err());

        // 4. Truncated stream detection (removed final chunk)
        let truncated_path = dir.join("truncated.shionwav");
        fs::write(&truncated_path, &cipher_disk[..cipher_disk.len() - 40]).unwrap();
        assert!(mgr.decrypt_audio_file(&logs_dir, &truncated_path).is_err());

        // 5. Locked vault denial
        mgr.lock();
        assert!(mgr.decrypt_audio_file(&logs_dir, &dst_enc).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_day_entry_and_personal_memory_vault_round_trip() {
        let dir = temp_dir("mem_entry_edit");
        let mut mgr = VaultManager::new();

        // 1. Plain mode memory + entry append + edit
        let entry = ConversionLogEntry {
            mode_label: "极速模式".to_string(),
            template_label: "智能顺滑".to_string(),
            model: "Qwen3.5-4B".to_string(),
            duration_ms: Some(210),
            raw_text: "测试石音输入法".to_string(),
            polished_text: "测试石音输入法。".to_string(),
            delivery_status: "已粘贴".to_string(),
            app_context: "WeChat".to_string(),
        };
        let (_p, stored) = append_encrypted_or_plain_log_scoped(
            &dir,
            RecordScope::Local,
            &entry,
        )
        .unwrap();
        save_memory_encrypted_or_plain_scoped(
            &dir,
            RecordScope::Local,
            br#"{"schema_version":1,"style_profile":{"tone_summary":"test"}}"#,
        )
        .unwrap();
        assert!(dir.join("local").join("personal_memory.json").is_file());

        // 2. Initialize vault -> migrates personal_memory.json -> .shionmem and .md -> .shionlog
        mgr.setup_pin(&dir, "A1B2C3", "A1B2C3").unwrap();
        assert!(dir.join("local").join("personal_memory.shionmem").is_file());
        assert!(!dir.join("local").join("personal_memory.json").is_file());

        let entries = mgr
            .read_day_entries_scoped(&dir, RecordScope::Local, &stored.date)
            .unwrap();
        assert_eq!(entries.len(), 1);
        let eid = entries[0].id.clone();

        let (before, updated) = mgr
            .update_day_entry_scoped(
                &dir,
                RecordScope::Local,
                &stored.date,
                &eid,
                "测试 ShionType。",
            )
            .unwrap();
        assert_eq!(before.polished_text, "测试石音输入法。");
        assert_eq!(updated.polished_text, "测试 ShionType。");
        assert!(updated.edited);

        let entries_after = mgr
            .read_day_entries_scoped(&dir, RecordScope::Local, &stored.date)
            .unwrap();
        assert_eq!(entries_after[0].polished_text, "测试 ShionType。");

        let mem_bytes = mgr
            .load_memory_decrypted_scoped(&dir, RecordScope::Local)
            .unwrap()
            .unwrap();
        assert!(String::from_utf8_lossy(&mem_bytes).contains("tone_summary"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn count_utterances_for_date_works_across_scopes_even_when_vault_locked() {
        let dir = temp_dir("count_locked");
        let mut mgr = VaultManager::new();
        mgr.setup_pin(&dir, "A1B2C3", "A1B2C3").unwrap();

        let mk = |raw: &str, polished: &str| ConversionLogEntry {
            mode_label: "极速模式".to_string(),
            template_label: "智能顺滑".to_string(),
            model: "Qwen3.5-4B".to_string(),
            duration_ms: Some(150),
            raw_text: raw.to_string(),
            polished_text: polished.to_string(),
            delivery_status: "已粘贴".to_string(),
            app_context: String::new(),
        };

        let (_, s1) =
            append_encrypted_or_plain_log_scoped(&dir, RecordScope::Local, &mk("一", "第一句。"))
                .unwrap();
        let (_, _) =
            append_encrypted_or_plain_log_scoped(&dir, RecordScope::Local, &mk("二", "第二句。"))
                .unwrap();
        let (_, _) =
            append_encrypted_or_plain_log_scoped(&dir, RecordScope::Cloud, &mk("三", "第三句。"))
                .unwrap();

        // Legacy root .md entry for the same date should also be included.
        fs::write(
            dir.join(format!("{}.md", s1.date)),
            "# ShionType 语音转换日志\n\n\
            ## 08:00:00 · 旧版 (默认 · Qwen · 100 ms)\n\
            - **原始转写**：旧记录\n\
            - **整理结果**：旧记录。\n\
            - **状态**：已粘贴\n\n---\n",
        )
        .unwrap();

        // Lock vault: zero-PII counter must still count all 4 entries without decrypting.
        mgr.lock();
        assert!(!mgr.is_unlocked());
        assert_eq!(count_utterances_for_date(&dir, &s1.date), 4);
        assert_eq!(count_utterances_for_date(&dir, "invalid-date"), 0);

        let _ = fs::remove_dir_all(&dir);
    }
}
