#[cfg(unix)]
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::{Command, Stdio};

/// Resolve a relative asset/model path across dev working dirs (`shion-type/` or `src-tauri/`)
/// and packaged executable locations.
pub fn resolve_workspace_or_exe_path(raw: &str) -> PathBuf {
    let candidate = PathBuf::from(raw);
    if candidate.is_absolute() {
        return candidate;
    }

    if let Ok(cwd) = std::env::current_dir() {
        let direct = cwd.join(&candidate);
        if direct.exists() {
            return direct;
        }
        if let Some(parent) = cwd.parent() {
            let parent_cand = parent.join(&candidate);
            if parent_cand.exists() {
                return parent_cand;
            }
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let exe_cand = exe_dir.join(&candidate);
            if exe_cand.exists() {
                return exe_cand;
            }
            // In debug builds (`src-tauri/target/debug/shion-type.exe`), walk up to workspace root.
            for ancestor in exe_dir.ancestors().take(4) {
                let up_cand = ancestor.join(&candidate);
                if up_cand.exists() {
                    return up_cand;
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME") {
        let app_sup_cand = PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("ShionType")
            .join(&candidate);
        if app_sup_cand.exists() {
            return app_sup_cand;
        }
    }

    candidate
}

pub fn find_geniex_binary() -> Option<PathBuf> {
    let exe_name = if cfg!(target_os = "windows") {
        "geniex.exe"
    } else {
        "geniex"
    };

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(exe_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        let mut candidates = Vec::new();
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let local_pb = PathBuf::from(local);
            candidates.push(local_pb.join("Programs").join("GenieX").join(exe_name));
            candidates.push(
                local_pb
                    .join("Programs")
                    .join("Qualcomm")
                    .join("GenieX")
                    .join(exe_name),
            );
            candidates.push(local_pb.join("GenieX").join(exe_name));
        }
        if let Ok(pf) = std::env::var("ProgramFiles") {
            let pf_pb = PathBuf::from(pf);
            candidates.push(pf_pb.join("GenieX").join(exe_name));
            candidates.push(pf_pb.join("Qualcomm").join("GenieX").join(exe_name));
        }
        if let Ok(profile) = std::env::var("USERPROFILE") {
            candidates.push(
                PathBuf::from(profile)
                    .join(".geniex")
                    .join("bin")
                    .join(exe_name),
            );
        }
        for cand in candidates {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    None
}

pub fn ensure_executable_bit(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(path) {
            let mut perms = meta.permissions();
            perms.set_mode(0o755);
            let _ = fs::set_permissions(path, perms);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

#[cfg_attr(not(unix), allow(dead_code))]
pub fn parse_versioned_dylib_name(fname: &str) -> Option<(&str, &str)> {
    let base = fname.strip_suffix(".dylib")?;
    let mut parts = base.rsplitn(4, '.');
    let patch = parts.next()?;
    let minor = parts.next()?;
    let major = parts.next()?;
    let stem = parts.next()?;
    if stem.is_empty()
        || [major, minor, patch]
            .iter()
            .any(|seg| seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some((stem, major))
}

pub fn ensure_macos_dylib_symlinks(bin_dir: &Path) {
    #[cfg(unix)]
    {
        if let Ok(entries) = fs::read_dir(bin_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.is_dir() || meta.file_type().is_symlink() {
                    continue;
                }
                let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if let Some((stem, major)) = parse_versioned_dylib_name(fname) {
                    let ver_alias = format!("{stem}.{major}.dylib");
                    let ver_path = bin_dir.join(&ver_alias);
                    if fs::symlink_metadata(&ver_path).is_err() {
                        let _ = std::os::unix::fs::symlink(fname, &ver_path);
                    }
                    let unver_alias = format!("{stem}.dylib");
                    let unver_path = bin_dir.join(&unver_alias);
                    if fs::symlink_metadata(&unver_path).is_err() {
                        let _ = std::os::unix::fs::symlink(&ver_alias, &unver_path);
                    }
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = bin_dir;
    }

    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("xattr")
            .args(["-cr", bin_dir.to_string_lossy().as_ref()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_workspace_or_exe_path_handles_absolute_and_relative() {
        let abs = if cfg!(target_os = "windows") {
            r"C:\ShionType\models"
        } else {
            "/tmp/ShionType/models"
        };
        assert_eq!(resolve_workspace_or_exe_path(abs), PathBuf::from(abs));

        let resolved = resolve_workspace_or_exe_path("Cargo.toml");
        assert!(resolved.ends_with("Cargo.toml"));
    }

    #[test]
    fn parse_versioned_dylib_name_handles_valid_and_invalid_inputs() {
        assert_eq!(
            parse_versioned_dylib_name("libggml-metal.1.2.0.dylib"),
            Some(("libggml-metal", "1"))
        );
        assert_eq!(parse_versioned_dylib_name("libllama.1.dylib"), None);
    }
}
