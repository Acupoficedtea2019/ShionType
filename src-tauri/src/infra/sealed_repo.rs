use crate::domain::{RecordScope, VaultStatus};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use pbkdf2::pbkdf2_hmac;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroize;

pub const PBKDF2_ITERS: u32 = 200_000;
pub const VAULT_META_FILENAME: &str = ".vault_meta.json";
pub const MAX_FAILED_ATTEMPTS: u32 = 5;
pub const LOCKOUT_SECS: u64 = 30;
pub const ENVELOPE_DOMAIN: &[u8] = b"shion-type-vault-v1";
pub const AUDIO_MAGIC: &[u8; 8] = b"SHWAV001";
pub const AUDIO_DOMAIN: &[u8] = b"shion-type-audio-v1";
pub const AUDIO_CHUNK_SIZE: usize = 1024 * 1024;
pub const MAX_AUDIO_CHUNK_SIZE: usize = 16 * 1024 * 1024;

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

pub fn meta_path(vault_root_dir: &Path) -> PathBuf {
    vault_root_dir.join(VAULT_META_FILENAME)
}

pub fn is_vault_initialized(vault_root_dir: &Path) -> bool {
    meta_path(vault_root_dir).is_file()
}

fn load_meta(vault_root_dir: &Path) -> Result<VaultMeta, String> {
    let path = meta_path(vault_root_dir);
    let raw = fs::read_to_string(&path).map_err(|e| format!("读取隐私锁元数据失败: {e}"))?;
    serde_json::from_str::<VaultMeta>(&raw).map_err(|e| format!("解析隐私锁元数据失败: {e}"))
}

fn atomic_write_bytes(dest: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建存储目录失败: {e}"))?;
    }
    let tmp_path = dest.with_extension("tmp");
    fs::write(&tmp_path, bytes).map_err(|e| format!("写入临时文件失败: {e}"))?;
    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(&tmp_path, dest).map_err(|e| format!("提交存储文件失败: {e}"))
}

fn save_meta(vault_root_dir: &Path, meta: &VaultMeta) -> Result<(), String> {
    fs::create_dir_all(vault_root_dir).map_err(|e| format!("创建日志目录失败: {e}"))?;
    let json = serde_json::to_string_pretty(meta)
        .map_err(|e| format!("序列化隐私锁元数据失败: {e}"))?;
    atomic_write_bytes(&meta_path(vault_root_dir), json.as_bytes())
        .map_err(|e| format!("写入隐私锁元数据失败: {e}"))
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

    let mut plain = cipher
        .decrypt(Nonce::from_slice(&nonce_vec), enc_priv.as_ref())
        .map_err(|_| "解封私钥失败".to_string())?;
    if plain.len() != 32 {
        plain.zeroize();
        return Err("解封后私钥长度无效".to_string());
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&plain);
    plain.zeroize();
    Ok(key)
}

pub fn load_public_key_bytes(vault_root_dir: &Path) -> Result<[u8; 32], String> {
    let meta = load_meta(vault_root_dir)?;
    let vec = B64
        .decode(&meta.public_key_b64)
        .map_err(|e| format!("解码公钥失败: {e}"))?;
    vec.try_into().map_err(|_| "公钥长度无效".to_string())
}

pub fn load_public_key_if_initialized(vault_root_dir: &Path) -> Result<Option<[u8; 32]>, String> {
    if !is_vault_initialized(vault_root_dir) {
        return Ok(None);
    }
    Ok(Some(load_public_key_bytes(vault_root_dir)?))
}

pub fn encrypt_envelope(public_key: &[u8; 32], plaintext: &[u8]) -> Result<String, String> {
    let target_pk = PublicKey::from(*public_key);
    let eph_secret = StaticSecret::random_from_rng(OsRng);
    let eph_pk = PublicKey::from(&eph_secret);
    let shared = eph_secret.diffie_hellman(&target_pk);

    let mut aes_key = derive_envelope_key(shared.as_bytes(), eph_pk.as_bytes());
    let cipher =
        Aes256Gcm::new_from_slice(&aes_key).map_err(|e| format!("初始化加密器失败: {e}"))?;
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
    let cipher =
        Aes256Gcm::new_from_slice(&aes_key).map_err(|e| format!("初始化解密器失败: {e}"))?;
    aes_key.zeroize();

    cipher
        .decrypt(Nonce::from_slice(&nonce_vec), ct.as_ref())
        .map_err(|_| "日志解密失败或密钥不匹配".to_string())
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
        let src_file = fs::File::open(src_path)
            .map_err(|e| format!("打开明文音频失败 ({}): {e}", src_path.display()))?;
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
    let file = fs::File::open(src_path)
        .map_err(|e| format!("打开加密音频失败 ({}): {e}", src_path.display()))?;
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

#[derive(Default)]
pub struct VaultKeyring {
    unlocked_secret: Option<[u8; 32]>,
    failed_attempts: u32,
    lockout_until: Option<Instant>,
}

impl Drop for VaultKeyring {
    fn drop(&mut self) {
        self.lock();
    }
}

impl VaultKeyring {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_unlocked(&self) -> bool {
        self.unlocked_secret.is_some()
    }

    pub fn secret_key(&self) -> Option<&[u8; 32]> {
        self.unlocked_secret.as_ref()
    }

    pub fn remaining_lockout_secs(&mut self) -> u64 {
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

    pub fn status(&mut self, vault_root_dir: &Path) -> VaultStatus {
        let initialized = is_vault_initialized(vault_root_dir);
        let locked_out_sec = self.remaining_lockout_secs();
        VaultStatus {
            initialized,
            unlocked: self.unlocked_secret.is_some(),
            locked_out_sec,
            failed_attempts: self.failed_attempts,
        }
    }

    pub fn lock(&mut self) {
        if let Some(mut key) = self.unlocked_secret.take() {
            key.zeroize();
        }
    }

    pub fn clear_lockout_and_lock(&mut self) {
        self.lock();
        self.failed_attempts = 0;
        self.lockout_until = None;
    }

    pub fn setup_pin_with_migration<F>(
        &mut self,
        vault_root_dir: &Path,
        pin: &str,
        confirm_pin: &str,
        migrate_all: F,
    ) -> Result<VaultStatus, String>
    where
        F: FnOnce(&[u8; 32]) -> Result<(), String>,
    {
        if is_vault_initialized(vault_root_dir) {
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
        save_meta(vault_root_dir, &meta)?;

        self.lock();
        self.unlocked_secret = Some(secret_bytes);
        secret_bytes.zeroize();
        self.failed_attempts = 0;
        self.lockout_until = None;

        migrate_all(public.as_bytes())?;
        Ok(self.status(vault_root_dir))
    }

    pub fn unlock(&mut self, vault_root_dir: &Path, pin: &str) -> Result<VaultStatus, String> {
        let meta = load_meta(vault_root_dir)?;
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
                return Err(format!(
                    "密码错误已达 {MAX_FAILED_ATTEMPTS} 次，请等待 {LOCKOUT_SECS} 秒后重试"
                ));
            }
            let remain = MAX_FAILED_ATTEMPTS.saturating_sub(self.failed_attempts);
            return Err(format!("密码错误，还可尝试 {remain} 次"));
        }

        let mut secret_bytes = decrypt_private_key(&meta, &norm)?;
        self.lock();
        self.unlocked_secret = Some(secret_bytes);
        secret_bytes.zeroize();
        self.failed_attempts = 0;
        self.lockout_until = None;
        Ok(self.status(vault_root_dir))
    }

    pub fn change_pin(
        &mut self,
        vault_root_dir: &Path,
        old_pin: &str,
        new_pin: &str,
        confirm_pin: &str,
    ) -> Result<VaultStatus, String> {
        let wait = self.remaining_lockout_secs();
        if wait > 0 {
            return Err(format!("连续输错过多，请 {wait} 秒后再试"));
        }
        let meta = load_meta(vault_root_dir)?;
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
        save_meta(vault_root_dir, &new_meta)?;

        self.lock();
        self.unlocked_secret = Some(secret_bytes);
        secret_bytes.zeroize();
        self.failed_attempts = 0;
        self.lockout_until = None;
        Ok(self.status(vault_root_dir))
    }

    pub fn require_unlocked(&self, vault_root_dir: &Path) -> Result<(), String> {
        if is_vault_initialized(vault_root_dir) && self.unlocked_secret.is_none() {
            return Err("隐私锁未解锁，无法访问私密记录".to_string());
        }
        Ok(())
    }

    pub fn decrypt_envelope(&self, vault_root_dir: &Path, line: &str) -> Result<Vec<u8>, String> {
        if is_vault_initialized(vault_root_dir) && self.unlocked_secret.is_none() {
            return Err("隐私锁未解锁，无法解密数据".to_string());
        }
        let Some(secret) = self.unlocked_secret.as_ref() else {
            return Err("隐私锁未解锁".to_string());
        };
        decrypt_envelope(secret, line)
    }

    pub fn decrypt_audio_file(&self, vault_root_dir: &Path, src_path: &Path) -> Result<Vec<u8>, String> {
        if is_vault_initialized(vault_root_dir) && self.unlocked_secret.is_none() {
            return Err("隐私锁未解锁，无法解密会议录音".to_string());
        }
        let Some(secret) = self.unlocked_secret.as_ref() else {
            return Err("隐私锁未解锁".to_string());
        };
        decrypt_shionwav_to_bytes(secret, src_path)
    }
}

pub struct SealedRepository<'a> {
    vault_root_dir: &'a Path,
}

impl<'a> SealedRepository<'a> {
    pub fn new(vault_root_dir: &'a Path) -> Self {
        Self { vault_root_dir }
    }

    pub fn is_sealed(&self) -> bool {
        is_vault_initialized(self.vault_root_dir)
    }

    pub fn public_key(&self) -> Result<Option<[u8; 32]>, String> {
        load_public_key_if_initialized(self.vault_root_dir)
    }

    pub fn scoped_dir(base_dir: &Path, scope: RecordScope) -> PathBuf {
        match scope {
            RecordScope::Local => base_dir.join("local"),
            RecordScope::Cloud => base_dir.join("cloud"),
        }
    }

    pub fn candidate_dirs_scoped_first(base_dir: &Path, scope: RecordScope) -> Vec<PathBuf> {
        let mut dirs = vec![Self::scoped_dir(base_dir, scope)];
        if scope == RecordScope::Local {
            dirs.push(base_dir.to_path_buf());
        }
        dirs
    }

    pub fn save_blob(
        &self,
        enc_path: &Path,
        plain_path: &Path,
        plain_bytes: &[u8],
    ) -> Result<bool, String> {
        if let Some(pk) = self.public_key()? {
            let env = encrypt_envelope(&pk, plain_bytes)?;
            atomic_write_bytes(enc_path, env.as_bytes())
                .map_err(|e| format!("写入加密数据失败: {e}"))?;
            if plain_path.is_file() {
                let _ = fs::remove_file(plain_path);
            }
            return Ok(true);
        }
        atomic_write_bytes(plain_path, plain_bytes)
            .map_err(|e| format!("写入明文数据失败: {e}"))?;
        Ok(false)
    }

    pub fn load_blob(
        &self,
        keyring: &VaultKeyring,
        enc_path: &Path,
        plain_path: &Path,
    ) -> Result<Option<Vec<u8>>, String> {
        keyring.require_unlocked(self.vault_root_dir)?;
        if enc_path.is_file() {
            let raw = fs::read_to_string(enc_path)
                .map_err(|e| format!("读取加密数据失败 ({}): {e}", enc_path.display()))?;
            let pt = keyring.decrypt_envelope(self.vault_root_dir, &raw)?;
            return Ok(Some(pt));
        }
        if plain_path.is_file() {
            let raw = fs::read(plain_path)
                .map_err(|e| format!("读取明文数据失败 ({}): {e}", plain_path.display()))?;
            return Ok(Some(raw));
        }
        Ok(None)
    }

    pub fn append_jsonl<T: Serialize>(&self, shion_path: &Path, item: &T) -> Result<bool, String> {
        let Some(pk) = self.public_key()? else {
            return Ok(false);
        };
        if let Some(parent) = shion_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建日志目录失败: {e}"))?;
        }
        let pt = serde_json::to_vec(item).map_err(|e| format!("序列化记录失败: {e}"))?;
        let line = encrypt_envelope(&pk, &pt)?;
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(shion_path)
            .map_err(|e| format!("打开加密日志文件失败: {e}"))?;
        writeln!(file, "{line}").map_err(|e| format!("写入加密日志行失败: {e}"))?;
        Ok(true)
    }

    pub fn read_jsonl<T: DeserializeOwned>(
        &self,
        keyring: &VaultKeyring,
        shion_path: &Path,
    ) -> Result<Vec<T>, String> {
        if !shion_path.is_file() {
            return Ok(Vec::new());
        }
        let Some(secret) = keyring.secret_key() else {
            return Err("隐私锁未解锁".to_string());
        };
        let content =
            fs::read_to_string(shion_path).map_err(|e| format!("读取加密日志失败: {e}"))?;
        let mut out = Vec::new();
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let pt = decrypt_envelope(secret, trimmed)?;
            if let Ok(item) = serde_json::from_slice::<T>(&pt) {
                out.push(item);
            }
        }
        Ok(out)
    }

    pub fn rewrite_jsonl<T: Serialize>(&self, shion_path: &Path, items: &[T]) -> Result<(), String> {
        let pk = load_public_key_bytes(self.vault_root_dir)?;
        let tmp_path = shion_path.with_extension("shionlog.tmp");
        {
            let mut file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&tmp_path)
                .map_err(|e| format!("打开临时加密日志文件失败: {e}"))?;
            for item in items {
                let pt =
                    serde_json::to_vec(item).map_err(|e| format!("序列化更新记录失败: {e}"))?;
                let env = encrypt_envelope(&pk, &pt)?;
                writeln!(file, "{env}").map_err(|e| format!("写入更新密文行失败: {e}"))?;
            }
        }
        if fs::rename(&tmp_path, shion_path).is_err() {
            let _ = fs::remove_file(shion_path);
            fs::rename(&tmp_path, shion_path)
                .map_err(|e| format!("替换加密日志文件失败: {e}"))?;
        }
        Ok(())
    }

    pub fn migrate_plain_blob(
        public_key: &[u8; 32],
        plain_path: &Path,
        enc_path: &Path,
    ) -> Result<(), String> {
        if plain_path.is_file() {
            if let Ok(bytes) = fs::read(plain_path) {
                if let Ok(env) = encrypt_envelope(public_key, &bytes) {
                    if let Some(parent) = enc_path.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    if fs::write(enc_path, env).is_ok() {
                        let _ = fs::remove_file(plain_path);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn seal_wavs_in_dir(
        public_key: &[u8; 32],
        src_dir: &Path,
        dst_dir: &Path,
    ) -> Result<(), String> {
        let Ok(entries) = fs::read_dir(src_dir) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let is_wav = p
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("wav"));
            if !is_wav {
                continue;
            }
            let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let dst = dst_dir.join(format!("{stem}.shionwav"));
            encrypt_and_remove_wav(public_key, &p, &dst)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::StoredLogEntry;

    fn tmp_dir(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "shion_type_sealed_repo_{name}_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn keyring_lockout_and_blob_jsonl_round_trip() {
        let root = tmp_dir("keyring");
        let mut kr = VaultKeyring::new();
        kr.setup_pin_with_migration(&root, "ab12cd", "AB12CD", |_| Ok(()))
            .unwrap();
        assert!(kr.is_unlocked());
        kr.lock();
        assert!(!kr.is_unlocked());

        let repo = SealedRepository::new(&root);
        let shion_path = root.join("local").join("2026-12-15.shionlog");
        let item = StoredLogEntry {
            id: "1".to_string(),
            date: "2026-12-15".to_string(),
            time: "12:00:00".to_string(),
            mode_label: "本地".to_string(),
            template_label: "去噪".to_string(),
            model: "Qwen".to_string(),
            duration_ms: Some(100),
            raw_text: "测试密文".to_string(),
            polished_text: "测试密文。".to_string(),
            delivery_status: "已粘贴".to_string(),
            app_context: String::new(),
            edited: false,
        };
        assert!(repo.append_jsonl(&shion_path, &item).unwrap());
        assert!(repo.read_jsonl::<StoredLogEntry>(&kr, &shion_path).is_err());

        kr.unlock(&root, "AB12CD").unwrap();
        let read_items: Vec<StoredLogEntry> = repo.read_jsonl(&kr, &shion_path).unwrap();
        assert_eq!(read_items.len(), 1);
        assert_eq!(read_items[0].polished_text, "测试密文。");

        let enc_blob = root.join("mem.shionmem");
        let plain_blob = root.join("mem.json");
        assert!(repo.save_blob(&enc_blob, &plain_blob, br#"{"ok":true}"#).unwrap());
        let loaded = repo.load_blob(&kr, &enc_blob, &plain_blob).unwrap().unwrap();
        assert_eq!(loaded, br#"{"ok":true}"#);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn shwav_chunked_encryption_and_decryption_round_trip() {
        let root = tmp_dir("shwav");
        let mut kr = VaultKeyring::new();
        kr.setup_pin_with_migration(&root, "xy1234", "XY1234", |_| Ok(()))
            .unwrap();
        let pk = load_public_key_bytes(&root).unwrap();

        let wav = root.join("mic.wav");
        let enc = root.join("mic.shionwav");
        let payload = vec![0x5Au8; AUDIO_CHUNK_SIZE + 512];
        fs::write(&wav, &payload).unwrap();
        encrypt_and_remove_wav(&pk, &wav, &enc).unwrap();
        assert!(!wav.exists());
        assert!(enc.is_file());

        let decrypted = kr.decrypt_audio_file(&root, &enc).unwrap();
        assert_eq!(decrypted, payload);

        let _ = fs::remove_dir_all(&root);
    }
}
