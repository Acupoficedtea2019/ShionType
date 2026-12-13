use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};
use zeroize::Zeroize;

pub const MASKED_KEY_SENTINEL: &str = "__SHION_ENCRYPTED_KEY_UNCHANGED__";
pub const DPAPI_PREFIX: &str = "enc:dpapi:v1:";
pub const KEYCHAIN_PREFIX: &str = "enc:keychain:v1:";
pub const LOCAL_AES_PREFIX: &str = "enc:local:v1:";

const LOCAL_KDF_DOMAIN: &[u8] = b"shion-type-cloud-secret-local-v1";
#[cfg(target_os = "macos")]
#[cfg_attr(test, allow(dead_code))]
const MACOS_KEYCHAIN_SERVICE: &str = "com.shiontype.desktop";
#[cfg(target_os = "macos")]
#[cfg_attr(test, allow(dead_code))]
const MACOS_KEYCHAIN_ACCOUNT: &str = "cloud_api_key";

pub fn is_encrypted_secret(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.starts_with(DPAPI_PREFIX)
        || trimmed.starts_with(KEYCHAIN_PREFIX)
        || trimmed.starts_with(LOCAL_AES_PREFIX)
}

pub fn mask_api_key_for_display(plaintext: &str) -> String {
    let trimmed = plaintext.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "••••••".to_string();
    }
    let prefix: String = chars.iter().take(4).collect();
    let suffix: String = chars[chars.len().saturating_sub(4)..].iter().collect();
    format!("{prefix}••••{suffix}")
}

pub fn redact_secret_in_text(text: &str, secret: Option<&str>) -> String {
    let Some(raw_secret) = secret.map(str::trim).filter(|s| s.chars().count() >= 6) else {
        return text.to_string();
    };
    if text.contains(raw_secret) {
        text.replace(raw_secret, "[REDACTED_API_KEY]")
    } else {
        text.to_string()
    }
}

fn derive_device_fallback_key() -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(LOCAL_KDF_DOMAIN);
    for var in [
        "USERPROFILE",
        "HOME",
        "USERNAME",
        "USER",
        "COMPUTERNAME",
        "HOSTNAME",
        "PROCESSOR_IDENTIFIER",
    ] {
        hasher.update(var.as_bytes());
        hasher.update(b"=");
        if let Ok(val) = std::env::var(var) {
            hasher.update(val.as_bytes());
        }
        hasher.update(b"\n");
    }
    let digest = hasher.finalize();
    let mut key = [0u8; 32];
    key.copy_from_slice(&digest);
    key
}

#[cfg_attr(target_os = "windows", allow(dead_code))]
fn encrypt_local_aes(plaintext: &str) -> Result<String, String> {
    let mut key = derive_device_fallback_key();
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| format!("初始化本地加密器失败: {e}"))?;
    key.zeroize();

    let mut nonce_bytes = [0u8; 12];
    OsRng.fill_bytes(&mut nonce_bytes);
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plaintext.as_bytes())
        .map_err(|e| format!("本地加密 API Key 失败: {e}"))?;

    let mut combined = Vec::with_capacity(12 + ct.len());
    combined.extend_from_slice(&nonce_bytes);
    combined.extend_from_slice(&ct);
    let encoded = B64.encode(&combined);
    combined.zeroize();
    Ok(format!("{LOCAL_AES_PREFIX}{encoded}"))
}

fn decrypt_local_aes(rest_b64: &str) -> Result<String, String> {
    let combined = B64
        .decode(rest_b64.trim())
        .map_err(|e| format!("解码本地密文 API Key 失败: {e}"))?;
    if combined.len() <= 12 {
        return Err("密文 API Key 长度无效".to_string());
    }
    let (nonce_bytes, ct) = combined.split_at(12);
    let mut key = derive_device_fallback_key();
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| format!("初始化本地解密器失败: {e}"))?;
    key.zeroize();

    let mut pt = cipher
        .decrypt(Nonce::from_slice(nonce_bytes), ct)
        .map_err(|_| "解密本地保存的 API Key 失败".to_string())?;
    let res = String::from_utf8(pt.clone()).map_err(|_| "API Key UTF-8 解码失败".to_string());
    pt.zeroize();
    res
}

#[cfg(target_os = "windows")]
fn encrypt_windows_dpapi(plaintext: &str) -> Result<String, String> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let mut bytes = plaintext.as_bytes().to_vec();
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();

    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    bytes.zeroize();
    ok.map_err(|e| format!("Windows DPAPI 加密 API Key 失败: {e}"))?;

    let slice = unsafe {
        std::slice::from_raw_parts(out_blob.pbData as *const u8, out_blob.cbData as usize)
    };
    let encoded = B64.encode(slice);
    unsafe {
        if !out_blob.pbData.is_null() {
            let _ = LocalFree(windows::Win32::Foundation::HLOCAL(
                out_blob.pbData as *mut _,
            ));
        }
    }
    let _ = encoded.len();
    Ok(format!("{DPAPI_PREFIX}{encoded}"))
}

#[cfg(target_os = "windows")]
fn decrypt_windows_dpapi(rest_b64: &str) -> Result<String, String> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let mut raw = B64
        .decode(rest_b64.trim())
        .map_err(|e| format!("解码 DPAPI API Key 失败: {e}"))?;
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: raw.len() as u32,
        pbData: raw.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB::default();
    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    raw.zeroize();
    ok.map_err(|e| format!("Windows DPAPI 解密 API Key 失败: {e}"))?;

    let slice = unsafe {
        std::slice::from_raw_parts(out_blob.pbData as *const u8, out_blob.cbData as usize)
    };
    let mut plain_bytes = slice.to_vec();
    unsafe {
        if !out_blob.pbData.is_null() {
            let _ = LocalFree(windows::Win32::Foundation::HLOCAL(
                out_blob.pbData as *mut _,
            ));
        }
    }
    let res = String::from_utf8(plain_bytes.clone())
        .map_err(|_| "解密后的 API Key 不是有效 UTF-8".to_string());
    plain_bytes.zeroize();
    res
}

#[cfg(target_os = "macos")]
#[cfg_attr(test, allow(dead_code))]
fn save_macos_keychain(plaintext: &str) -> Result<(), String> {
    use std::process::Command;
    let output = Command::new("/usr/bin/security")
        .args([
            "add-generic-password",
            "-U",
            "-T",
            "/usr/bin/security",
            "-s",
            MACOS_KEYCHAIN_SERVICE,
            "-a",
            MACOS_KEYCHAIN_ACCOUNT,
            "-w",
            plaintext,
        ])
        .output()
        .map_err(|e| format!("调用 macOS Keychain 失败: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(format!("写入 macOS Keychain 失败: {stderr}"))
    }
}

#[cfg(target_os = "macos")]
fn load_macos_keychain() -> Result<String, String> {
    use std::process::Command;
    let output = Command::new("/usr/bin/security")
        .args([
            "find-generic-password",
            "-s",
            MACOS_KEYCHAIN_SERVICE,
            "-a",
            MACOS_KEYCHAIN_ACCOUNT,
            "-w",
        ])
        .output()
        .map_err(|e| format!("读取 macOS Keychain 失败: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(format!("读取 macOS Keychain 凭据失败: {stderr}"))
    }
}

#[cfg(target_os = "macos")]
#[cfg_attr(test, allow(dead_code))]
fn delete_macos_keychain() {
    use std::process::Command;
    let _ = Command::new("/usr/bin/security")
        .args([
            "delete-generic-password",
            "-s",
            MACOS_KEYCHAIN_SERVICE,
            "-a",
            MACOS_KEYCHAIN_ACCOUNT,
        ])
        .output();
}

pub fn encrypt_cloud_api_key(plaintext: &str) -> Result<String, String> {
    let trimmed = plaintext.trim();
    if trimmed.is_empty() {
        clear_stored_cloud_api_key();
        return Ok(String::new());
    }
    if is_encrypted_secret(trimmed) {
        return Ok(trimmed.to_string());
    }

    #[cfg(target_os = "windows")]
    {
        return encrypt_windows_dpapi(trimmed);
    }

    #[cfg(all(target_os = "macos", not(test)))]
    {
        if save_macos_keychain(trimmed).is_ok()
            && load_macos_keychain().ok().as_deref() == Some(trimmed)
        {
            return Ok(format!("{KEYCHAIN_PREFIX}{MACOS_KEYCHAIN_ACCOUNT}"));
        }
        return encrypt_local_aes(trimmed);
    }

    #[cfg(all(target_os = "macos", test))]
    {
        return encrypt_local_aes(trimmed);
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        encrypt_local_aes(trimmed)
    }
}

pub fn decrypt_cloud_api_key(stored: &str) -> Result<String, String> {
    let trimmed = stored.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    if let Some(rest) = trimmed.strip_prefix(DPAPI_PREFIX) {
        #[cfg(target_os = "windows")]
        {
            return decrypt_windows_dpapi(rest);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = rest;
            return Err("DPAPI 密文仅支持在 Windows 上解密".to_string());
        }
    }
    if let Some(_rest) = trimmed.strip_prefix(KEYCHAIN_PREFIX) {
        #[cfg(target_os = "macos")]
        {
            return load_macos_keychain();
        }
        #[cfg(not(target_os = "macos"))]
        {
            return Err("Keychain 凭据仅支持在 macOS 上读取".to_string());
        }
    }
    if let Some(rest) = trimmed.strip_prefix(LOCAL_AES_PREFIX) {
        return decrypt_local_aes(rest);
    }
    Ok(trimmed.to_string())
}

pub fn clear_stored_cloud_api_key() {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        delete_macos_keychain();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_secret_round_trip() {
        assert_eq!(encrypt_cloud_api_key("").unwrap(), "");
        assert_eq!(decrypt_cloud_api_key("").unwrap(), "");
    }

    #[test]
    fn platform_secret_round_trip_never_exposes_plaintext() {
        let raw = "sk-shiontype-test-9876543210abcdef";
        let enc = encrypt_cloud_api_key(raw).unwrap();
        assert!(is_encrypted_secret(&enc));
        assert!(!enc.contains(raw));
        assert!(!enc.contains("9876543210"));
        let dec = decrypt_cloud_api_key(&enc).unwrap();
        assert_eq!(dec, raw);
    }

    #[test]
    fn local_aes_fallback_round_trip() {
        let raw = "sk-ant-api03-secret-token";
        let enc = encrypt_local_aes(raw).unwrap();
        assert!(enc.starts_with(LOCAL_AES_PREFIX));
        assert!(!enc.contains("secret-token"));
        let rest = enc.strip_prefix(LOCAL_AES_PREFIX).unwrap();
        assert_eq!(decrypt_local_aes(rest).unwrap(), raw);
    }

    #[test]
    fn mask_api_key_hides_middle_chars() {
        assert_eq!(mask_api_key_for_display(""), "");
        assert_eq!(mask_api_key_for_display("sk-123"), "••••••");
        assert_eq!(mask_api_key_for_display("sk-abcdef123456"), "sk-a••••3456");
    }

    #[test]
    fn redact_secret_scrubs_error_text() {
        let secret = "sk-super-secret-value";
        let msg = "请求云端推理服务失败: bearer sk-super-secret-value rejected";
        let scrubbed = redact_secret_in_text(msg, Some(secret));
        assert!(!scrubbed.contains(secret));
        assert!(scrubbed.contains("[REDACTED_API_KEY]"));
    }
}
