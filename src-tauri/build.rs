use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[allow(dead_code)]
#[path = "src/correction/brain_codec.rs"]
mod brain_codec;

fn build_embedded_shion_brain_bin() {
    let json_rel = "assets/shion_brain.json";
    println!("cargo:rerun-if-changed={json_rel}");
    println!("cargo:rerun-if-changed=src/correction/brain_codec.rs");

    let json_text = std::fs::read_to_string(json_rel)
        .unwrap_or_else(|e| panic!("failed to read {json_rel}: {e}"));
    let spec: brain_codec::ShionBrainSpec = serde_json::from_str(&json_text)
        .unwrap_or_else(|e| panic!("failed to parse {json_rel}: {e}"));
    let canonical = spec
        .canonicalized()
        .unwrap_or_else(|e| panic!("invalid weights in {json_rel}: {e}"));
    let bin = brain_codec::encode_pack_bin(&canonical)
        .unwrap_or_else(|e| panic!("failed to pack {json_rel} into SHU1 binary: {e}"));
    let decoded = brain_codec::decode_pack_bin(&bin)
        .unwrap_or_else(|e| panic!("round-trip decode failed for compiled shion_brain.bin: {e}"));
    assert_eq!(
        decoded.spec, canonical,
        "round-trip spec mismatch when compiling {json_rel} -> shion_brain.bin"
    );

    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR not set by Cargo");
    let out_path = Path::new(&out_dir).join("shion_brain.bin");
    std::fs::write(&out_path, &bin)
        .unwrap_or_else(|e| panic!("failed to write {}: {e}", out_path.display()));
}

fn format_utc_timestamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02} {hour:02}:{minute:02} UTC")
}

fn resolve_git_sha() -> String {
    if let Ok(env_sha) = std::env::var("GITHUB_SHA") {
        let trimmed = env_sha.trim();
        if trimmed.len() >= 7 {
            return trimmed.chars().take(7).collect();
        }
    }
    if let Ok(env_sha) = std::env::var("SHION_GIT_SHA") {
        let trimmed = env_sha.trim();
        if !trimmed.is_empty() {
            return trimmed.chars().take(12).collect();
        }
    }
    if let Ok(out) = Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
    {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return s;
            }
        }
    }
    "unknown".to_string()
}

const WINDOWS_APP_MANIFEST: &str = r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false" />
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}" />
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, PerMonitor</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>"#;

fn main() {
    build_embedded_shion_brain_bin();

    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    println!("cargo:rerun-if-env-changed=SHION_GIT_SHA");
    println!("cargo:rerun-if-env-changed=SHION_BUILD_TIME");
    println!("cargo:rerun-if-env-changed=SHION_SIGNING_MODE");
    println!("cargo:rerun-if-changed=../.git/HEAD");
    if let Ok(head_content) = std::fs::read_to_string("../.git/HEAD") {
        if let Some(ref_path) = head_content.trim().strip_prefix("ref:") {
            let ref_path = ref_path.trim();
            if !ref_path.is_empty() {
                let full_ref = format!("../.git/{ref_path}");
                if std::path::Path::new(&full_ref).exists() {
                    println!("cargo:rerun-if-changed={full_ref}");
                }
            }
        }
    }
    if std::path::Path::new("../.git/packed-refs").exists() {
        println!("cargo:rerun-if-changed=../.git/packed-refs");
    }

    let git_sha = resolve_git_sha();
    let build_time = std::env::var("SHION_BUILD_TIME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            format_utc_timestamp(secs)
        });
    let signing_mode = std::env::var("SHION_SIGNING_MODE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "local".to_string());

    println!("cargo:rustc-env=SHION_GIT_SHA={git_sha}");
    println!("cargo:rustc-env=SHION_BUILD_TIME={build_time}");
    println!("cargo:rustc-env=SHION_SIGNING_MODE={signing_mode}");

    let windows = tauri_build::WindowsAttributes::new().app_manifest(WINDOWS_APP_MANIFEST);
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
        .expect("failed to run tauri-build");
}
