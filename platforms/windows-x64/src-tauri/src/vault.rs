use crate::storage::{self, ConversionLogEntry};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use chrono::Local;
use pbkdf2::pbkdf2_hmac;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroize;

const PBKDF2_ITERS: u32 = 200_000;
const VAULT_META_FILENAME: &str = ".vault_meta.json";
const MAX_FAILED_ATTEMPTS: u32 = 5;
const LOCKOUT_SECS: u64 = 30;
const ENVELOPE_DOMAIN: &[u8] = b"shion-type-vault-v1";
const AUDIO_MAGIC: &[u8; 8] = b"SHWAV001";
const AUDIO_DOMAIN: &[u8] = b"shion-type-audio-v1";
const AUDIO_CHUNK_SIZE: usize = 1024 * 1024;
const MAX_AUDIO_CHUNK_SIZE: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredLogEntry {
    pub id: String,
    pub date: String,
    pub time: String,
    pub mode_label: String,
    pub template_label: String,
    pub model: String,
    pub duration_ms: Option<u64>,
    pub raw_text: String,
    pub polished_text: String,
    pub delivery_status: String,
    #[serde(default)]
    pub app_context: String,
    #[serde(default)]
    pub edited: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct VaultMeta {
    version: u32,
    auth_salt_b64: String,
    auth_hash_b64: String,
    enc_salt_b64: String,
    public_key_b64: String,
    encrypted_private_key_b64: String,
    private_key_nonce_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CipherEnvelope {
    v: u32,
    epk: String,
    n: String,
    ct: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultStatus {
    pub initialized: bool,
    pub unlocked: bool,
    pub locked_out_sec: u64,
    pub failed_attempts: u32,
}

pub struct VaultManager {
    unlocked_secret: Option<[u8; 32]>,
    failed_attempts: u32,
    lockout_until: Option<Instant>,
}

impl Default for VaultManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for VaultManager {
    fn drop(&mut self) {
        self.lock();
    }
}

/// Validates and normalizes a 6-character alphanumeric PIN (uppercase, mixed digit + letter).
pub fn validate_pin(raw: &str) -> Result<String, String> {
    let normalized = raw.trim().to_ascii_uppercase();
    if normalized.chars().count() != 6 {
        return Err("密码必须为 6 位数字与字母组合".to_string());
    }
    let mut has_digit = false;
    let mut has_alpha = false;
    for ch in normalized.chars() {
        if ch.is_ascii_digit() {
            has_digit = true;
        } else if ch.is_ascii_uppercase() {
            has_alpha = true;
        } else {
            return Err("密码仅支持数字 (0-9) 与英文字母 (A-Z)".to_string());
        }
    }
    if !has_digit || !has_alpha {
        return Err("密码须同时包含数字和字母".to_string());
    }
    Ok(normalized)
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn derive_pbkdf2(pin: &str, salt: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    pbkdf2_hmac::<Sha256>(pin.as_bytes(), salt, PBKDF2_ITERS, &mut out);
    out
}

fn derive_envelope_key(shared: &[u8; 32], epk: &[u8; 32]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(ENVELOPE_DOMAIN);
    hasher.update(shared);
    hasher.update(epk);
    let digest = hasher.finalize();
    let mut key = [0u8; 32];
    key.copy_from_slice(&digest);
    key
}

fn meta_path(logs_dir: &Path) -> PathBuf {
    logs_dir.join(VAULT_META_FILENAME)
}

pub fn summaries_dir(logs_dir: &Path) -> PathBuf {
    logs_dir.join("summaries")
}

pub fn scoped_logs_dir(logs_dir: &Path, scope: crate::state::RecordScope) -> PathBuf {
    match scope {
        crate::state::RecordScope::Local => logs_dir.join("local"),
        crate::state::RecordScope::Cloud => logs_dir.join("cloud"),
    }
}

#[allow(dead_code)]
pub fn scoped_summaries_dir(logs_dir: &Path, scope: crate::state::RecordScope) -> PathBuf {
    summaries_dir(&scoped_logs_dir(logs_dir, scope))
}

pub fn is_vault_initialized(logs_dir: &Path) -> bool {
    meta_path(logs_dir).is_file()
}

fn load_meta(logs_dir: &Path) -> Result<VaultMeta, String> {
    let path = meta_path(logs_dir);
    let raw = fs::read_to_string(&path)
        .map_err(|e| format!("读取隐私锁元数据失败: {e}"))?;
    serde_json::from_str::<VaultMeta>(&raw).map_err(|e| format!("解析隐私锁元数据失败: {e}"))
}

fn save_meta(logs_dir: &Path, meta: &VaultMeta) -> Result<(), String> {
    fs::create_dir_all(logs_dir).map_err(|e| format!("创建日志目录失败: {e}"))?;
    let json = serde_json::to_string_pretty(meta)
        .map_err(|e| format!("序列化隐私锁元数据失败: {e}"))?;
    fs::write(meta_path(logs_dir), json).map_err(|e| format!("写入隐私锁元数据失败: {e}"))
}

pub fn encrypt_envelope(public_key: &[u8; 32], plaintext: &[u8]) -> Result<String, String> {
    let target_pk = PublicKey::from(*public_key);
    let eph_secret = StaticSecret::random_from_rng(OsRng);
    let eph_pk = PublicKey::from(&eph_secret);
    let shared = eph_secret.diffie_hellman(&target_pk);

    let mut aes_key = derive_envelope_key(shared.as_bytes(), eph_pk.as_bytes());
    let cipher = Aes256Gcm::new_from_slice(&aes_key)
        .map_err(|e| format!("初始化加密器失败: {e}"))?;
    aes_key.zeroize();

    let mut nonce_bytes = [0u8; 12];
    OsRng.fill_bytes(&mut nonce_bytes);
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plaintext)
        .map_err(|e| format!("数据加密失败: {e}"))?;

    let env = CipherEnvelope {
        v: 1,
        epk: B64.encode(eph_pk.as_bytes()),
        n: B64.encode(nonce_bytes),
        ct: B64.encode(ciphertext),
    };
    serde_json::to_string(&env).map_err(|e| format!("序列化密文失败: {e}"))
}

pub fn decrypt_envelope(secret_key: &[u8; 32], line: &str) -> Result<Vec<u8>, String> {
    let env: CipherEnvelope =
        serde_json::from_str(line.trim()).map_err(|e| format!("密文格式无效: {e}"))?;
    if env.v != 1 {
        return Err(format!("不支持的密文版本: {}", env.v));
    }
    let epk_vec = B64
        .decode(&env.epk)
        .map_err(|e| format!("解码公钥失败: {e}"))?;
    let epk_arr: [u8; 32] = epk_vec
        .try_into()
        .map_err(|_| "密文临时公钥长度无效".to_string())?;
    let nonce_vec = B64
        .decode(&env.n)
        .map_err(|e| format!("解码 nonce 失败: {e}"))?;
    if nonce_vec.len() != 12 {
        return Err("密文 nonce 长度无效".to_string());
    }
    let ct = B64
        .decode(&env.ct)
        .map_err(|e| format!("解码密文内容失败: {e}"))?;

    let secret = StaticSecret::from(*secret_key);
    let eph_pk = PublicKey::from(epk_arr);
    let shared = secret.diffie_hellman(&eph_pk);

    let mut aes_key = derive_envelope_key(shared.as_bytes(), &epk_arr);
    let cipher = Aes256Gcm::new_from_slice(&aes_key)
        .map_err(|e| format!("初始化解密器失败: {e}"))?;
    aes_key.zeroize();

    cipher
        .decrypt(Nonce::from_slice(&nonce_vec), ct.as_ref())
        .map_err(|_| "日志解密失败或密钥不匹配".to_string())
}

fn derive_audio_key(shared: &[u8; 32], epk: &[u8; 32], nonce_prefix: &[u8; 8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(AUDIO_DOMAIN);
    hasher.update(shared);
    hasher.update(epk);
    hasher.update(nonce_prefix);
    let digest = hasher.finalize();
    let mut key = [0u8; 32];
    key.copy_from_slice(&digest);
    key
}

fn read_chunk<R: Read>(reader: &mut R, max_len: usize) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; max_len];
    let mut total = 0usize;
    while total < max_len {
        let n = reader
            .read(&mut buf[total..])
            .map_err(|e| format!("读取音频分片失败: {e}"))?;
        if n == 0 {
            break;
        }
        total += n;
    }
    buf.truncate(total);
    Ok(buf)
}

pub fn encrypt_file_to_shionwav(
    public_key: &[u8; 32],
    src_path: &Path,
    dst_path: &Path,
) -> Result<(), String> {
    if let Some(parent) = dst_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建加密音频目录失败: {e}"))?;
    }

    let tmp_name = dst_path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| format!("{s}.tmp"))
        .unwrap_or_else(|| "audio.shionwav.tmp".to_string());
    let tmp_path = dst_path.with_file_name(tmp_name);

    let res = (|| -> Result<(), String> {
        let src_file =
            fs::File::open(src_path).map_err(|e| format!("打开明文音频失败 ({}): {e}", src_path.display()))?;
        let mut reader = BufReader::new(src_file);

        let target_pk = PublicKey::from(*public_key);
        let eph_secret = StaticSecret::random_from_rng(OsRng);
        let eph_pk = PublicKey::from(&eph_secret);
        let shared = eph_secret.diffie_hellman(&target_pk);

        let mut nonce_prefix = [0u8; 8];
        OsRng.fill_bytes(&mut nonce_prefix);

        let mut aes_key = derive_audio_key(shared.as_bytes(), eph_pk.as_bytes(), &nonce_prefix);
        let cipher = Aes256Gcm::new_from_slice(&aes_key)
            .map_err(|e| format!("初始化音频加密器失败: {e}"))?;
        aes_key.zeroize();

        let out_file = fs::File::create(&tmp_path)
            .map_err(|e| format!("创建临时加密音频失败 ({}): {e}", tmp_path.display()))?;
        let mut writer = BufWriter::new(out_file);

        writer
            .write_all(AUDIO_MAGIC)
            .and_then(|_| writer.write_all(eph_pk.as_bytes()))
            .and_then(|_| writer.write_all(&nonce_prefix))
            .and_then(|_| writer.write_all(&(AUDIO_CHUNK_SIZE as u32).to_le_bytes()))
            .map_err(|e| format!("写入加密音频头失败: {e}"))?;

        let mut current = read_chunk(&mut reader, AUDIO_CHUNK_SIZE)?;
        let mut chunk_idx: u32 = 0;

        loop {
            let next = if current.len() == AUDIO_CHUNK_SIZE {
                read_chunk(&mut reader, AUDIO_CHUNK_SIZE)?
            } else {
                Vec::new()
            };
            let flags: u8 = if next.is_empty() { 1 } else { 0 };

            let mut nonce = [0u8; 12];
            nonce[..8].copy_from_slice(&nonce_prefix);
            nonce[8..].copy_from_slice(&chunk_idx.to_le_bytes());

            let mut aad = [0u8; 5];
            aad[..4].copy_from_slice(&chunk_idx.to_le_bytes());
            aad[4] = flags;

            let ct = cipher
                .encrypt(
                    Nonce::from_slice(&nonce),
                    Payload {
                        msg: &current,
                        aad: &aad,
                    },
                )
                .map_err(|e| format!("加密音频分片失败: {e}"))?;

            writer
                .write_all(&(ct.len() as u32).to_le_bytes())
                .and_then(|_| writer.write_all(&[flags]))
                .and_then(|_| writer.write_all(&ct))
                .map_err(|e| format!("写入加密音频分片失败: {e}"))?;

            if flags == 1 {
                break;
            }
            current = next;
            chunk_idx = chunk_idx
                .checked_add(1)
                .ok_or_else(|| "音频分片数量超出限制".to_string())?;
        }

        writer
            .flush()
            .map_err(|e| format!("刷新加密音频缓冲失败: {e}"))?;
        drop(writer);

        if dst_path.exists() {
            let _ = fs::remove_file(dst_path);
        }
        fs::rename(&tmp_path, dst_path)
            .map_err(|e| format!("落盘加密音频失败 ({}): {e}", dst_path.display()))?;
        Ok(())
    })();

    if res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    res
}

pub fn encrypt_and_remove_wav(
    public_key: &[u8; 32],
    src_wav: &Path,
    dst_shionwav: &Path,
) -> Result<(), String> {
    encrypt_file_to_shionwav(public_key, src_wav, dst_shionwav)?;
    if src_wav != dst_shionwav {
        fs::remove_file(src_wav)
            .map_err(|e| format!("删除明文 WAV 文件失败 ({}): {e}", src_wav.display()))?;
    }
    Ok(())
}

pub fn decrypt_shionwav_to_bytes(secret_key: &[u8; 32], src_path: &Path) -> Result<Vec<u8>, String> {
    let file =
        fs::File::open(src_path).map_err(|e| format!("打开加密音频失败 ({}): {e}", src_path.display()))?;
    let mut reader = BufReader::new(file);

    let mut header = [0u8; 52];
    reader
        .read_exact(&mut header)
        .map_err(|e| format!("读取加密音频头失败: {e}"))?;

    if &header[..8] != AUDIO_MAGIC {
        return Err("无效的加密音频格式标识".to_string());
    }

    let mut epk_arr = [0u8; 32];
    epk_arr.copy_from_slice(&header[8..40]);

    let mut nonce_prefix = [0u8; 8];
    nonce_prefix.copy_from_slice(&header[40..48]);

    let chunk_size = u32::from_le_bytes([header[48], header[49], header[50], header[51]]) as usize;
    if chunk_size == 0 || chunk_size > MAX_AUDIO_CHUNK_SIZE {
        return Err("加密音频分片大小无效".to_string());
    }

    let secret = StaticSecret::from(*secret_key);
    let eph_pk = PublicKey::from(epk_arr);
    let shared = secret.diffie_hellman(&eph_pk);

    let mut aes_key = derive_audio_key(shared.as_bytes(), &epk_arr, &nonce_prefix);
    let cipher = Aes256Gcm::new_from_slice(&aes_key)
        .map_err(|e| format!("初始化音频解密器失败: {e}"))?;
    aes_key.zeroize();

    let mut out = Vec::new();
    let mut chunk_idx: u32 = 0;

    loop {
        let mut len_buf = [0u8; 4];
        reader
            .read_exact(&mut len_buf)
            .map_err(|_| "加密音频数据不完整或被截断".to_string())?;
        let ct_len = u32::from_le_bytes(len_buf) as usize;
        if ct_len < 16 || ct_len > chunk_size + 1024 {
            return Err("加密音频分片长度异常".to_string());
        }

        let mut flag_buf = [0u8; 1];
        reader
            .read_exact(&mut flag_buf)
            .map_err(|_| "加密音频标志位缺失".to_string())?;
        let flags = flag_buf[0];

        let mut ct = vec![0u8; ct_len];
        reader
            .read_exact(&mut ct)
            .map_err(|_| "加密音频分片内容被截断".to_string())?;

        let mut nonce = [0u8; 12];
        nonce[..8].copy_from_slice(&nonce_prefix);
        nonce[8..].copy_from_slice(&chunk_idx.to_le_bytes());

        let mut aad = [0u8; 5];
        aad[..4].copy_from_slice(&chunk_idx.to_le_bytes());
        aad[4] = flags;

        let plain = cipher
            .decrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &ct,
                    aad: &aad,
                },
            )
            .map_err(|_| "音频解密失败或密钥不匹配".to_string())?;

        out.extend_from_slice(&plain);

        if flags == 1 {
            let mut trailing = [0u8; 1];
            let extra = reader
                .read(&mut trailing)
                .map_err(|e| format!("校验加密音频结尾失败: {e}"))?;
            if extra != 0 {
                return Err("加密音频尾部存在多余异常数据".to_string());
            }
            break;
        } else if flags != 0 {
            return Err("未知的加密音频分片标志".to_string());
        }

        chunk_idx = chunk_idx
            .checked_add(1)
            .ok_or_else(|| "音频分片索引溢出".to_string())?;
    }

    Ok(out)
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
            unlocked_secret: None,
            failed_attempts: 0,
            lockout_until: None,
        }
    }

    pub fn is_unlocked(&self) -> bool {
        self.unlocked_secret.is_some()
    }

    pub fn status(&mut self, logs_dir: &Path) -> VaultStatus {
        let initialized = is_vault_initialized(logs_dir);
        let locked_out_sec = self.remaining_lockout_secs();
        VaultStatus {
            initialized,
            unlocked: self.unlocked_secret.is_some(),
            locked_out_sec,
            failed_attempts: self.failed_attempts,
        }
    }

    fn remaining_lockout_secs(&mut self) -> u64 {
        if let Some(until) = self.lockout_until {
            let now = Instant::now();
            if now < until {
                return (until - now).as_secs().saturating_add(1);
            }
            self.lockout_until = None;
            self.failed_attempts = 0;
        }
        0
    }

    pub fn lock(&mut self) {
        if let Some(mut key) = self.unlocked_secret.take() {
            key.zeroize();
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn setup_pin(
        &mut self,
        logs_dir: &Path,
        pin: &str,
        confirm_pin: &str,
    ) -> Result<VaultStatus, String> {
        self.setup_pin_with_meetings(logs_dir, None, pin, confirm_pin)
    }

    pub fn setup_pin_with_meetings(
        &mut self,
        logs_dir: &Path,
        meetings_dir: Option<&Path>,
        pin: &str,
        confirm_pin: &str,
    ) -> Result<VaultStatus, String> {
        if is_vault_initialized(logs_dir) {
            return Err("隐私密码已存在，请直接使用验证解锁或修改密码".to_string());
        }
        let norm = validate_pin(pin)?;
        let norm_confirm = validate_pin(confirm_pin)?;
        if norm != norm_confirm {
            return Err("两次输入的密码不一致".to_string());
        }

        let mut auth_salt = [0u8; 16];
        let mut enc_salt = [0u8; 16];
        OsRng.fill_bytes(&mut auth_salt);
        OsRng.fill_bytes(&mut enc_salt);

        let auth_hash = derive_pbkdf2(&norm, &auth_salt);
        let mut kek = derive_pbkdf2(&norm, &enc_salt);

        let secret = StaticSecret::random_from_rng(OsRng);
        let public = PublicKey::from(&secret);
        let mut secret_bytes = secret.to_bytes();

        let cipher = Aes256Gcm::new_from_slice(&kek)
            .map_err(|e| format!("初始化密钥封装器失败: {e}"))?;
        kek.zeroize();

        let mut priv_nonce = [0u8; 12];
        OsRng.fill_bytes(&mut priv_nonce);
        let enc_priv = cipher
            .encrypt(Nonce::from_slice(&priv_nonce), secret_bytes.as_ref())
            .map_err(|e| format!("加密私钥失败: {e}"))?;

        let meta = VaultMeta {
            version: 1,
            auth_salt_b64: B64.encode(auth_salt),
            auth_hash_b64: B64.encode(auth_hash),
            enc_salt_b64: B64.encode(enc_salt),
            public_key_b64: B64.encode(public.as_bytes()),
            encrypted_private_key_b64: B64.encode(enc_priv),
            private_key_nonce_b64: B64.encode(priv_nonce),
        };
        save_meta(logs_dir, &meta)?;

        // Migrate any pre-existing plaintext logs & plain summaries (legacy root, local/, cloud/) and meetings into encrypted format.
        migrate_plaintext_dir_to_vault(logs_dir, public.as_bytes())?;
        let local_dir = scoped_logs_dir(logs_dir, crate::state::RecordScope::Local);
        if local_dir.is_dir() {
            migrate_plaintext_dir_to_vault(&local_dir, public.as_bytes())?;
        }
        let cloud_dir = scoped_logs_dir(logs_dir, crate::state::RecordScope::Cloud);
        if cloud_dir.is_dir() {
            migrate_plaintext_dir_to_vault(&cloud_dir, public.as_bytes())?;
        }
        if let Some(m_dir) = meetings_dir {
            crate::meeting::migrate_plaintext_meetings_to_vault(m_dir, public.as_bytes())?;
        }

        self.lock();
        self.unlocked_secret = Some(secret_bytes);
        secret_bytes.zeroize();
        self.failed_attempts = 0;
        self.lockout_until = None;
        Ok(self.status(logs_dir))
    }

    pub fn unlock(&mut self, logs_dir: &Path, pin: &str) -> Result<VaultStatus, String> {
        let meta = load_meta(logs_dir)?;
        let wait = self.remaining_lockout_secs();
        if wait > 0 {
            return Err(format!("连续输错过多，请 {wait} 秒后再试"));
        }

        let norm = validate_pin(pin)?;
        let auth_salt = B64
            .decode(&meta.auth_salt_b64)
            .map_err(|e| format!("解码验证盐值失败: {e}"))?;
        let expected_hash = B64
            .decode(&meta.auth_hash_b64)
            .map_err(|e| format!("解码验证哈希失败: {e}"))?;
        let candidate_hash = derive_pbkdf2(&norm, &auth_salt);

        if !ct_eq(&candidate_hash, &expected_hash) {
            self.failed_attempts = self.failed_attempts.saturating_add(1);
            if self.failed_attempts >= MAX_FAILED_ATTEMPTS {
                self.lockout_until = Some(Instant::now() + Duration::from_secs(LOCKOUT_SECS));
                return Err(format!("密码错误已达 {MAX_FAILED_ATTEMPTS} 次，请等待 {LOCKOUT_SECS} 秒后重试"));
            }
            let remain = MAX_FAILED_ATTEMPTS.saturating_sub(self.failed_attempts);
            return Err(format!("密码错误，还可尝试 {remain} 次"));
        }

        let secret_bytes = decrypt_private_key(&meta, &norm)?;
        self.lock();
        self.unlocked_secret = Some(secret_bytes);
        self.failed_attempts = 0;
        self.lockout_until = None;
        Ok(self.status(logs_dir))
    }

    pub fn change_pin(
        &mut self,
        logs_dir: &Path,
        old_pin: &str,
        new_pin: &str,
        confirm_pin: &str,
    ) -> Result<VaultStatus, String> {
        let wait = self.remaining_lockout_secs();
        if wait > 0 {
            return Err(format!("连续输错过多，请 {wait} 秒后再试"));
        }
        let meta = load_meta(logs_dir)?;
        let old_norm = validate_pin(old_pin)?;
        let new_norm = validate_pin(new_pin)?;
        let confirm_norm = validate_pin(confirm_pin)?;
        if new_norm != confirm_norm {
            return Err("两次输入的新密码不一致".to_string());
        }

        let auth_salt = B64
            .decode(&meta.auth_salt_b64)
            .map_err(|e| format!("解码验证盐值失败: {e}"))?;
        let expected_hash = B64
            .decode(&meta.auth_hash_b64)
            .map_err(|e| format!("解码验证哈希失败: {e}"))?;
        if !ct_eq(&derive_pbkdf2(&old_norm, &auth_salt), &expected_hash) {
            self.failed_attempts = self.failed_attempts.saturating_add(1);
            if self.failed_attempts >= MAX_FAILED_ATTEMPTS {
                self.lockout_until = Some(Instant::now() + Duration::from_secs(LOCKOUT_SECS));
            }
            return Err("原密码验证失败".to_string());
        }

        let mut secret_bytes = decrypt_private_key(&meta, &old_norm)?;
        let mut new_auth_salt = [0u8; 16];
        let mut new_enc_salt = [0u8; 16];
        OsRng.fill_bytes(&mut new_auth_salt);
        OsRng.fill_bytes(&mut new_enc_salt);

        let new_auth_hash = derive_pbkdf2(&new_norm, &new_auth_salt);
        let mut new_kek = derive_pbkdf2(&new_norm, &new_enc_salt);

        let cipher = Aes256Gcm::new_from_slice(&new_kek)
            .map_err(|e| format!("初始化密钥封装器失败: {e}"))?;
        new_kek.zeroize();

        let mut priv_nonce = [0u8; 12];
        OsRng.fill_bytes(&mut priv_nonce);
        let enc_priv = cipher
            .encrypt(Nonce::from_slice(&priv_nonce), secret_bytes.as_ref())
            .map_err(|e| format!("重新加密私钥失败: {e}"))?;

        let new_meta = VaultMeta {
            version: 1,
            auth_salt_b64: B64.encode(new_auth_salt),
            auth_hash_b64: B64.encode(new_auth_hash),
            enc_salt_b64: B64.encode(new_enc_salt),
            public_key_b64: meta.public_key_b64,
            encrypted_private_key_b64: B64.encode(enc_priv),
            private_key_nonce_b64: B64.encode(priv_nonce),
        };
        save_meta(logs_dir, &new_meta)?;

        self.lock();
        self.unlocked_secret = Some(secret_bytes);
        secret_bytes.zeroize();
        self.failed_attempts = 0;
        self.lockout_until = None;
        Ok(self.status(logs_dir))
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
        self.lock();
        self.failed_attempts = 0;
        self.lockout_until = None;

        let _ = fs::remove_file(meta_path(logs_dir));
        for dir in [
            logs_dir.to_path_buf(),
            scoped_logs_dir(logs_dir, crate::state::RecordScope::Local),
            scoped_logs_dir(logs_dir, crate::state::RecordScope::Cloud),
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
        if is_vault_initialized(logs_dir) && self.unlocked_secret.is_none() {
            return Err("隐私锁未解锁，无法访问私密记录".to_string());
        }
        Ok(())
    }

    pub fn decrypt_for_vault(&self, logs_dir: &Path, envelope_line: &str) -> Result<Vec<u8>, String> {
        if is_vault_initialized(logs_dir) && self.unlocked_secret.is_none() {
            return Err("隐私锁未解锁，无法解密数据".to_string());
        }
        let Some(secret) = self.unlocked_secret.as_ref() else {
            return Err("隐私锁未解锁".to_string());
        };
        decrypt_envelope(secret, envelope_line)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn decrypt_audio_file(&self, logs_dir: &Path, src_path: &Path) -> Result<Vec<u8>, String> {
        if is_vault_initialized(logs_dir) && self.unlocked_secret.is_none() {
            return Err("隐私锁未解锁，无法解密会议录音".to_string());
        }
        let Some(secret) = self.unlocked_secret.as_ref() else {
            return Err("隐私锁未解锁".to_string());
        };
        decrypt_shionwav_to_bytes(secret, src_path)
    }

    #[allow(dead_code)]
    pub fn list_log_dates(&self, logs_dir: &Path) -> Result<Vec<String>, String> {
        if is_vault_initialized(logs_dir) && self.unlocked_secret.is_none() {
            return Err("隐私锁未解锁，无法读取日期列表".to_string());
        }
        let mut dates = BTreeSet::new();
        collect_dates_from_dir(logs_dir, &mut dates);
        Ok(dates.into_iter().rev().collect())
    }

    pub fn list_log_dates_scoped(
        &self,
        logs_dir: &Path,
        scope: crate::state::RecordScope,
    ) -> Result<Vec<String>, String> {
        self.require_unlocked(logs_dir)?;
        let mut dates = BTreeSet::new();
        let scoped = scoped_logs_dir(logs_dir, scope);
        collect_dates_from_dir(&scoped, &mut dates);
        if scope == crate::state::RecordScope::Local {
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
        self.read_day_entries_from_dir(logs_dir, date)
    }

    pub fn read_day_entries_scoped(
        &self,
        logs_dir: &Path,
        scope: crate::state::RecordScope,
        date: &str,
    ) -> Result<Vec<StoredLogEntry>, String> {
        let date = validate_date_str(date)?;
        self.require_unlocked(logs_dir)?;
        let mut out = Vec::new();
        if scope == crate::state::RecordScope::Local {
            out.extend(self.read_day_entries_from_dir(logs_dir, date)?);
        }
        let scoped = scoped_logs_dir(logs_dir, scope);
        out.extend(self.read_day_entries_from_dir(&scoped, date)?);
        Ok(out)
    }

    fn read_day_entries_from_dir(
        &self,
        target_dir: &Path,
        date: &str,
    ) -> Result<Vec<StoredLogEntry>, String> {
        let mut out = Vec::new();
        let shionlog_path = target_dir.join(format!("{date}.shionlog"));
        if shionlog_path.is_file() {
            let Some(secret) = self.unlocked_secret.as_ref() else {
                return Err("隐私锁未解锁".to_string());
            };
            let content = fs::read_to_string(&shionlog_path)
                .map_err(|e| format!("读取加密日志失败: {e}"))?;
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let pt = decrypt_envelope(secret, trimmed)?;
                if let Ok(item) = serde_json::from_slice::<StoredLogEntry>(&pt) {
                    out.push(item);
                }
            }
        }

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
        self.load_summary_from_dir(logs_dir, date)
    }

    pub fn load_summary_decrypted_scoped(
        &self,
        logs_dir: &Path,
        scope: crate::state::RecordScope,
        date: &str,
    ) -> Result<Option<Vec<u8>>, String> {
        let date = validate_date_str(date)?;
        self.require_unlocked(logs_dir)?;
        let scoped = scoped_logs_dir(logs_dir, scope);
        if let Some(bytes) = self.load_summary_from_dir(&scoped, date)? {
            return Ok(Some(bytes));
        }
        if scope == crate::state::RecordScope::Local {
            return self.load_summary_from_dir(logs_dir, date);
        }
        Ok(None)
    }

    fn load_summary_from_dir(
        &self,
        target_dir: &Path,
        date: &str,
    ) -> Result<Option<Vec<u8>>, String> {
        let sum_dir = summaries_dir(target_dir);
        let stsum = sum_dir.join(format!("{date}.stsum"));
        if stsum.is_file() {
            let Some(secret) = self.unlocked_secret.as_ref() else {
                return Err("隐私锁未解锁".to_string());
            };
            let raw = fs::read_to_string(&stsum)
                .map_err(|e| format!("读取加密汇总失败: {e}"))?;
            let pt = decrypt_envelope(secret, &raw)?;
            return Ok(Some(pt));
        }

        let plain = sum_dir.join(format!("{date}.json"));
        if plain.is_file() {
            let raw = fs::read(&plain).map_err(|e| format!("读取汇总失败: {e}"))?;
            return Ok(Some(raw));
        }
        Ok(None)
    }

    pub fn update_day_entry_scoped(
        &self,
        vault_root_dir: &Path,
        scope: crate::state::RecordScope,
        date: &str,
        entry_id: &str,
        new_polished_text: &str,
    ) -> Result<(StoredLogEntry, StoredLogEntry), String> {
        let date = validate_date_str(date)?;
        self.require_unlocked(vault_root_dir)?;

        let mut candidate_dirs = vec![scoped_logs_dir(vault_root_dir, scope)];
        if scope == crate::state::RecordScope::Local {
            candidate_dirs.push(vault_root_dir.to_path_buf());
        }

        for dir in candidate_dirs {
            let shionlog_path = dir.join(format!("{date}.shionlog"));
            if shionlog_path.is_file() {
                let Some(secret) = self.unlocked_secret.as_ref() else {
                    return Err("隐私锁未解锁".to_string());
                };
                let content = fs::read_to_string(&shionlog_path)
                    .map_err(|e| format!("读取加密日志失败: {e}"))?;
                let mut items = Vec::new();
                for line in content.lines() {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let pt = decrypt_envelope(secret, trimmed)?;
                    if let Ok(item) = serde_json::from_slice::<StoredLogEntry>(&pt) {
                        items.push(item);
                    }
                }
                if let Some(pos) = items.iter().position(|e| e.id == entry_id) {
                    let before = items[pos].clone();
                    items[pos].polished_text = new_polished_text.to_string();
                    items[pos].edited = true;
                    let updated = items[pos].clone();

                    let pk = load_public_key_bytes(vault_root_dir)?;
                    let tmp_path = dir.join(format!("{date}.shionlog.tmp"));
                    {
                        let mut file = OpenOptions::new()
                            .create(true)
                            .write(true)
                            .truncate(true)
                            .open(&tmp_path)
                            .map_err(|e| format!("打开临时加密日志文件失败: {e}"))?;
                        for item in &items {
                            let pt = serde_json::to_vec(item)
                                .map_err(|e| format!("序列化更新记录失败: {e}"))?;
                            let env = encrypt_envelope(&pk, &pt)?;
                            writeln!(file, "{env}")
                                .map_err(|e| format!("写入更新密文行失败: {e}"))?;
                        }
                    }
                    if fs::rename(&tmp_path, &shionlog_path).is_err() {
                        let _ = fs::remove_file(&shionlog_path);
                        fs::rename(&tmp_path, &shionlog_path)
                            .map_err(|e| format!("替换加密日志文件失败: {e}"))?;
                    }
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
        scope: crate::state::RecordScope,
    ) -> Result<Option<Vec<u8>>, String> {
        self.require_unlocked(vault_root_dir)?;
        let scoped = scoped_logs_dir(vault_root_dir, scope);
        let enc_path = scoped.join("personal_memory.shionmem");
        if enc_path.is_file() {
            let Some(secret) = self.unlocked_secret.as_ref() else {
                return Err("隐私锁未解锁，无法读取个人记忆".to_string());
            };
            let raw = fs::read_to_string(&enc_path)
                .map_err(|e| format!("读取加密个人记忆失败: {e}"))?;
            let pt = decrypt_envelope(secret, &raw)?;
            return Ok(Some(pt));
        }

        let plain_path = scoped.join("personal_memory.json");
        if plain_path.is_file() {
            let raw = fs::read(&plain_path)
                .map_err(|e| format!("读取个人记忆文件失败: {e}"))?;
            return Ok(Some(raw));
        }
        Ok(None)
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

fn decrypt_private_key(meta: &VaultMeta, pin: &str) -> Result<[u8; 32], String> {
    let enc_salt = B64
        .decode(&meta.enc_salt_b64)
        .map_err(|e| format!("解码加密盐值失败: {e}"))?;
    let nonce_vec = B64
        .decode(&meta.private_key_nonce_b64)
        .map_err(|e| format!("解码私钥 nonce 失败: {e}"))?;
    let enc_priv = B64
        .decode(&meta.encrypted_private_key_b64)
        .map_err(|e| format!("解码私钥密文失败: {e}"))?;
    if nonce_vec.len() != 12 {
        return Err("私钥 nonce 长度无效".to_string());
    }
    let mut kek = derive_pbkdf2(pin, &enc_salt);
    let cipher = Aes256Gcm::new_from_slice(&kek)
        .map_err(|e| format!("初始化密钥解封器失败: {e}"))?;
    kek.zeroize();

    let plain = cipher
        .decrypt(Nonce::from_slice(&nonce_vec), enc_priv.as_ref())
        .map_err(|_| "解封私钥失败".to_string())?;
    let key_arr: [u8; 32] = plain
        .try_into()
        .map_err(|_| "解封后私钥长度无效".to_string())?;
    Ok(key_arr)
}

pub fn load_public_key_if_initialized(logs_dir: &Path) -> Result<Option<[u8; 32]>, String> {
    if !is_vault_initialized(logs_dir) {
        return Ok(None);
    }
    Ok(Some(load_public_key_bytes(logs_dir)?))
}

fn load_public_key_bytes(logs_dir: &Path) -> Result<[u8; 32], String> {
    let meta = load_meta(logs_dir)?;
    let vec = B64
        .decode(&meta.public_key_b64)
        .map_err(|e| format!("解码公钥失败: {e}"))?;
    vec.try_into().map_err(|_| "公钥长度无效".to_string())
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
                if let Ok(bytes) = fs::read(&path) {
                    if let Ok(env) = encrypt_envelope(public_key, &bytes) {
                        let target = sum_dir.join(format!("{stem}.stsum"));
                        if fs::write(&target, env).is_ok() {
                            let _ = fs::remove_file(&path);
                        }
                    }
                }
            }
        }
    }

    let plain_mem = logs_dir.join("personal_memory.json");
    if plain_mem.is_file() {
        if let Ok(bytes) = fs::read(&plain_mem) {
            if let Ok(env) = encrypt_envelope(public_key, &bytes) {
                let target = logs_dir.join("personal_memory.shionmem");
                if fs::write(&target, env).is_ok() {
                    let _ = fs::remove_file(&plain_mem);
                }
            }
        }
    }
    Ok(())
}

pub fn save_memory_encrypted_or_plain_scoped(
    vault_root_dir: &Path,
    scope: crate::state::RecordScope,
    json_bytes: &[u8],
) -> Result<(), String> {
    let target_dir = scoped_logs_dir(vault_root_dir, scope);
    fs::create_dir_all(&target_dir).map_err(|e| format!("创建个人记忆目录失败: {e}"))?;

    if is_vault_initialized(vault_root_dir) {
        let pk = load_public_key_bytes(vault_root_dir)?;
        let env = encrypt_envelope(&pk, json_bytes)?;
        let target = target_dir.join("personal_memory.shionmem");
        fs::write(&target, env).map_err(|e| format!("写入加密个人记忆失败: {e}"))?;
        let plain = target_dir.join("personal_memory.json");
        if plain.is_file() {
            let _ = fs::remove_file(plain);
        }
        return Ok(());
    }

    let plain = target_dir.join("personal_memory.json");
    fs::write(plain, json_bytes).map_err(|e| format!("写入个人记忆失败: {e}"))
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
    scope: crate::state::RecordScope,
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
    if is_vault_initialized(vault_root_dir) {
        fs::create_dir_all(target_dir).map_err(|e| format!("创建日志目录失败: {e}"))?;
        let pk = load_public_key_bytes(vault_root_dir)?;
        let pt = serde_json::to_vec(&stored).map_err(|e| format!("序列化记录失败: {e}"))?;
        let line = encrypt_envelope(&pk, &pt)?;
        let file_path = target_dir.join(format!("{}.shionlog", stored.date));
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file_path)
            .map_err(|e| format!("打开加密日志文件失败: {e}"))?;
        writeln!(file, "{line}").map_err(|e| format!("写入加密日志行失败: {e}"))?;
        return Ok((file_path, stored));
    }

    let path = storage::append_daily_markdown_log(target_dir, entry)?;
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
    scope: crate::state::RecordScope,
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
    fs::create_dir_all(&sum_dir).map_err(|e| format!("创建汇总目录失败: {e}"))?;

    if is_vault_initialized(vault_root_dir) {
        let pk = load_public_key_bytes(vault_root_dir)?;
        let env = encrypt_envelope(&pk, json_bytes)?;
        let path = sum_dir.join(format!("{date}.stsum"));
        return fs::write(path, env).map_err(|e| format!("写入加密汇总失败: {e}"));
    }

    let path = sum_dir.join(format!("{date}.json"));
    fs::write(path, json_bytes).map_err(|e| format!("写入汇总缓存失败: {e}"))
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
            crate::state::RecordScope::Local,
            &local_entry,
        )
        .unwrap();
        let (cloud_path, stored_c) = append_encrypted_or_plain_log_scoped(
            &dir,
            crate::state::RecordScope::Cloud,
            &cloud_entry,
        )
        .unwrap();

        assert!(local_path.starts_with(dir.join("local")));
        assert!(cloud_path.starts_with(dir.join("cloud")));

        let local_read = mgr
            .read_day_entries_scoped(&dir, crate::state::RecordScope::Local, &stored_l.date)
            .unwrap();
        let cloud_read = mgr
            .read_day_entries_scoped(&dir, crate::state::RecordScope::Cloud, &stored_c.date)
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
            .list_log_dates_scoped(&dir, crate::state::RecordScope::Local)
            .unwrap();
        let cloud_dates = mgr
            .list_log_dates_scoped(&dir, crate::state::RecordScope::Cloud)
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
            crate::state::RecordScope::Local,
            &entry,
        )
        .unwrap();
        save_memory_encrypted_or_plain_scoped(
            &dir,
            crate::state::RecordScope::Local,
            br#"{"schema_version":1,"style_profile":{"tone_summary":"test"}}"#,
        )
        .unwrap();
        assert!(dir.join("local").join("personal_memory.json").is_file());

        // 2. Initialize vault -> migrates personal_memory.json -> .shionmem and .md -> .shionlog
        mgr.setup_pin(&dir, "A1B2C3", "A1B2C3").unwrap();
        assert!(dir.join("local").join("personal_memory.shionmem").is_file());
        assert!(!dir.join("local").join("personal_memory.json").is_file());

        let entries = mgr
            .read_day_entries_scoped(&dir, crate::state::RecordScope::Local, &stored.date)
            .unwrap();
        assert_eq!(entries.len(), 1);
        let eid = entries[0].id.clone();

        let (before, updated) = mgr
            .update_day_entry_scoped(
                &dir,
                crate::state::RecordScope::Local,
                &stored.date,
                &eid,
                "测试 ShionType。",
            )
            .unwrap();
        assert_eq!(before.polished_text, "测试石音输入法。");
        assert_eq!(updated.polished_text, "测试 ShionType。");
        assert!(updated.edited);

        let entries_after = mgr
            .read_day_entries_scoped(&dir, crate::state::RecordScope::Local, &stored.date)
            .unwrap();
        assert_eq!(entries_after[0].polished_text, "测试 ShionType。");

        let mem_bytes = mgr
            .load_memory_decrypted_scoped(&dir, crate::state::RecordScope::Local)
            .unwrap()
            .unwrap();
        assert!(String::from_utf8_lossy(&mem_bytes).contains("tone_summary"));

        let _ = fs::remove_dir_all(&dir);
    }
}
