//! Release version checking and verified self-update for `palveni-node`.
//!
//! Every update downloads `SHA256SUMS` from the release, streams the matching
//! platform archive to disk while computing its SHA-256 digest, verifies the
//! digest before extraction, smoke-tests the extracted binary (`--version`),
//! and swaps it into place atomically on the target filesystem.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::Context as _;
use palveni_connect_proto::time::unix_now;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::config::{UpdateConfig, secure_or_loopback};

/// Maximum accepted release archive size (256 MiB).
const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
/// Maximum accepted `SHA256SUMS` size (256 KiB).
const MAX_CHECKSUMS_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallKind {
    Standalone,
    Systemd,
    Launchd,
    MacosApp,
    WindowsApp,
    Container,
    Synology,
    Fnos,
    Android,
}

impl InstallKind {
    pub fn supports_binary_replace(self) -> bool {
        matches!(
            self,
            Self::Standalone | Self::Systemd | Self::Launchd | Self::MacosApp | Self::WindowsApp
        )
    }
}

/// Snapshot of version & self-update state shown by CLI, `paln`, Web UI and
/// desktop applications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateView {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub release_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub install_kind: InstallKind,
    pub can_self_update: bool,
    pub auto_update: bool,
    pub checking: bool,
    pub applying: bool,
    pub last_checked_at: Option<u64>,
    pub last_error: Option<String>,
    pub pending_restart_version: Option<String>,
    pub manual_command: Option<String>,
}

impl Default for UpdateView {
    fn default() -> Self {
        let exe = std::env::current_exe().ok();
        let kind = detect_install_kind(exe.as_deref());
        let can_self_update = exe
            .as_deref()
            .is_some_and(|path| can_replace_target(kind, path));
        let manual_command = manual_command_for(kind, can_self_update);
        Self {
            current_version: env!("CARGO_PKG_VERSION").to_owned(),
            latest_version: None,
            update_available: false,
            release_url: None,
            asset_name: None,
            asset_url: None,
            install_kind: kind,
            can_self_update,
            auto_update: false,
            checking: false,
            applying: false,
            last_checked_at: None,
            last_error: None,
            pending_restart_version: None,
            manual_command,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub version: String,
    pub release_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub checksums_url: Option<String>,
}

fn lock_mutex<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Parses `vX.Y.Z` or `X.Y.Z` (ignoring trailing `-rc1` / `+meta`) into `(X, Y, Z)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

pub fn normalize_version_tag(tag: &str) -> Option<String> {
    let (maj, min, pat) = parse_semver(tag)?;
    Some(format!("{maj}.{min}.{pat}"))
}

/// Best-effort cleanup of `.old` / `.new` staging files left from a previous
/// self-update on Windows or macOS.
pub fn cleanup_stale_files() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if let Some(dir) = exe.parent() {
        cleanup_dir_staging(dir);
    }
    #[cfg(target_os = "macos")]
    if let Some(bundle) = find_macos_app_bundle(&exe)
        && let Some(parent) = bundle.parent()
    {
        cleanup_dir_staging(parent);
    }
}

fn cleanup_dir_staging(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let lossy = name.to_string_lossy();
        if lossy.ends_with(".exe.old")
            || lossy.starts_with(".palveni-node.new.")
            || lossy.starts_with(".PalveniNode.new.")
            || lossy.starts_with(".paln.new.")
            || lossy.starts_with(".Palveni Node.app.old.")
            || lossy.starts_with(".Palveni Node.app.new.")
        {
            let path = entry.path();
            if path.is_dir() {
                let _ = std::fs::remove_dir_all(&path);
            } else {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

pub fn detect_install_kind(exe: Option<&Path>) -> InstallKind {
    if cfg!(target_os = "android") {
        return InstallKind::Android;
    }
    if Path::new("/.dockerenv").exists()
        || Path::new("/run/.containerenv").exists()
        || std::env::var_os("KUBERNETES_SERVICE_HOST").is_some()
    {
        return InstallKind::Container;
    }
    let exe_str = exe
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    if std::env::var_os("SYNOPKG_PKGDEST").is_some()
        || exe_str.starts_with("/var/packages/PalveniNode/")
    {
        return InstallKind::Synology;
    }
    if std::env::var_os("TRIM_APPDEST").is_some() || exe_str.starts_with("/var/apps/palveninode/") {
        return InstallKind::Fnos;
    }
    #[cfg(target_os = "macos")]
    if let Some(path) = exe
        && find_macos_app_bundle(path).is_some()
    {
        return InstallKind::MacosApp;
    }
    #[cfg(target_os = "macos")]
    if Path::new("/Library/LaunchDaemons/com.palveni.node.plist").exists() {
        return InstallKind::Launchd;
    }
    if cfg!(windows)
        && let Some(parent) = exe.and_then(Path::parent)
        && parent.join("PalveniNode.exe").exists()
    {
        return InstallKind::WindowsApp;
    }
    if cfg!(target_os = "linux")
        && (std::env::var_os("INVOCATION_ID").is_some()
            || Path::new("/etc/systemd/system/palveni-node.service").exists()
            || Path::new("/lib/systemd/system/palveni-node.service").exists()
            || Path::new("/usr/lib/systemd/system/palveni-node.service").exists())
    {
        return InstallKind::Systemd;
    }
    InstallKind::Standalone
}

#[cfg(target_os = "macos")]
fn find_macos_app_bundle(exe: &Path) -> Option<PathBuf> {
    let mut cursor = Some(exe);
    while let Some(path) = cursor {
        if path.extension().and_then(|e| e.to_str()) == Some("app") {
            return Some(path.to_path_buf());
        }
        cursor = path.parent();
    }
    None
}

/// Checks whether the current process has filesystem permission to atomically
/// replace `exe` (or its enclosing `.app` bundle on macOS).
pub fn can_replace_current_exe() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let kind = detect_install_kind(Some(&exe));
    can_replace_target(kind, &exe)
}

pub fn can_replace_target(kind: InstallKind, exe: &Path) -> bool {
    if !kind.supports_binary_replace() {
        return false;
    }
    #[cfg(target_os = "macos")]
    if kind == InstallKind::MacosApp {
        let Some(bundle) = find_macos_app_bundle(exe) else {
            return false;
        };
        // App Translocation mounts quarantined bundles on a read-only volume.
        if bundle.to_string_lossy().contains("/AppTranslocation/") {
            return false;
        }
        return bundle.parent().is_some_and(probe_dir_writable);
    }
    let resolved = exe.canonicalize().unwrap_or_else(|_| exe.to_path_buf());
    resolved.parent().is_some_and(probe_dir_writable)
}

fn probe_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(
        ".palveni-write-probe-{}-{}",
        std::process::id(),
        unix_now()
    ));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(file) => {
            drop(file);
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn manual_command_for(kind: InstallKind, can_self_update: bool) -> Option<String> {
    match kind {
        InstallKind::Container => Some("docker compose pull && docker compose up -d".to_owned()),
        InstallKind::Standalone | InstallKind::Systemd | InstallKind::Launchd
            if !can_self_update =>
        {
            Some("sudo palveni-node update".to_owned())
        }
        _ => None,
    }
}

fn select_asset<'a>(
    kind: InstallKind,
    os: &str,
    arch: &str,
    version: &str,
    assets: &'a [GithubAsset],
) -> Option<&'a GithubAsset> {
    match kind {
        InstallKind::MacosApp => {
            let expected = format!("palveni-node-{version}-macos-universal.dmg");
            assets.iter().find(|a| a.name == expected)
        }
        InstallKind::Synology => {
            let syn_arch = match arch {
                "x86_64" => "x86_64",
                "aarch64" => "armv8",
                _ => return None,
            };
            let prefix = format!("PalveniNode-{syn_arch}-{version}-");
            assets
                .iter()
                .find(|a| a.name.starts_with(&prefix) && a.name.ends_with(".spk"))
        }
        InstallKind::Fnos => {
            let fn_arch = match arch {
                "x86_64" => "x86",
                "aarch64" => "arm",
                _ => return None,
            };
            let expected = format!("palveninode_{version}_{fn_arch}.fpk");
            assets.iter().find(|a| a.name == expected)
        }
        InstallKind::Android => {
            let expected = format!("palveni-node-{version}-android.apk");
            assets.iter().find(|a| a.name == expected)
        }
        InstallKind::WindowsApp | InstallKind::Standalone if os == "windows" => {
            if arch != "x86_64" {
                return None;
            }
            let expected = format!("palveni-node-{version}-windows-x86_64.zip");
            assets.iter().find(|a| a.name == expected)
        }
        _ if os == "macos" => {
            let expected = format!("palveni-node-{version}-macos-universal.tar.gz");
            assets.iter().find(|a| a.name == expected)
        }
        _ if os == "linux" => {
            let linux_arch = match arch {
                "x86_64" => "x86_64",
                "aarch64" => "aarch64",
                _ => return None,
            };
            let expected = format!("palveni-node-{version}-linux-{linux_arch}.tar.gz");
            assets.iter().find(|a| a.name == expected)
        }
        _ => None,
    }
}

pub fn lookup_sha256<'a>(checksums_text: &'a str, asset_name: &str) -> Option<&'a str> {
    for raw_line in checksums_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(rest) = parts.next() else {
            continue;
        };
        let file = rest.trim_start_matches('*');
        let file_base = file.rsplit('/').next().unwrap_or(file);
        if file_base == asset_name
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash);
        }
    }
    None
}

fn http_client() -> anyhow::Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(concat!("palveni-node/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .build()
        .context("cannot build update HTTP client")
}

pub async fn fetch_latest_release(api_url: &str, kind: InstallKind) -> anyhow::Result<ReleaseInfo> {
    fetch_latest_release_for(api_url, kind, std::env::consts::OS, std::env::consts::ARCH).await
}

async fn fetch_latest_release_for(
    api_url: &str,
    kind: InstallKind,
    os: &str,
    arch: &str,
) -> anyhow::Result<ReleaseInfo> {
    if !secure_or_loopback(api_url) {
        anyhow::bail!("release API URL must use https://");
    }
    let client = http_client()?;
    let response = client
        .get(api_url)
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .with_context(|| format!("cannot reach release server {api_url}"))?;
    if !response.status().is_success() {
        anyhow::bail!(
            "release server returned HTTP {}",
            response.status().as_u16()
        );
    }
    let release: GithubRelease = response
        .json()
        .await
        .context("invalid release metadata JSON")?;
    if release.draft || release.prerelease {
        anyhow::bail!("latest release is marked draft or prerelease");
    }
    let version = normalize_version_tag(&release.tag_name)
        .ok_or_else(|| anyhow::anyhow!("unrecognized release tag `{}`", release.tag_name))?;
    let asset = select_asset(kind, os, arch, &version, &release.assets);
    let checksums = release.assets.iter().find(|a| a.name == "SHA256SUMS");
    Ok(ReleaseInfo {
        version,
        release_url: release.html_url,
        asset_name: asset.map(|a| a.name.clone()),
        asset_url: asset.map(|a| a.browser_download_url.clone()),
        checksums_url: checksums.map(|a| a.browser_download_url.clone()),
    })
}

async fn download_verified_asset(
    client: &reqwest::Client,
    release: &ReleaseInfo,
    dest_dir: &Path,
) -> anyhow::Result<PathBuf> {
    let asset_name = release
        .asset_name
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("no release package matches this platform"))?;
    let asset_url = release
        .asset_url
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("release package download URL is missing"))?;
    let checksums_url = release
        .checksums_url
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("release is missing SHA256SUMS"))?;

    if !secure_or_loopback(asset_url) || !secure_or_loopback(checksums_url) {
        anyhow::bail!("release download URLs must use https://");
    }
    if asset_name.contains('/') || asset_name.contains('\\') || asset_name.contains("..") {
        anyhow::bail!("unsafe asset filename `{asset_name}`");
    }

    let sums_resp = client
        .get(checksums_url)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .context("cannot download SHA256SUMS")?;
    if !sums_resp.status().is_success() {
        anyhow::bail!(
            "SHA256SUMS download failed with HTTP {}",
            sums_resp.status().as_u16()
        );
    }
    let sums_bytes = sums_resp
        .bytes()
        .await
        .context("cannot read SHA256SUMS body")?;
    if sums_bytes.len() > MAX_CHECKSUMS_BYTES {
        anyhow::bail!("SHA256SUMS exceeds size limit");
    }
    let sums_text = std::str::from_utf8(&sums_bytes).context("SHA256SUMS is not UTF-8")?;
    let expected_hex = lookup_sha256(sums_text, asset_name)
        .ok_or_else(|| anyhow::anyhow!("`{asset_name}` is not listed in SHA256SUMS"))?
        .to_ascii_lowercase();

    let archive_path = dest_dir.join(asset_name);
    let mut resp = client
        .get(asset_url)
        .send()
        .await
        .with_context(|| format!("cannot download {asset_name}"))?;
    if !resp.status().is_success() {
        anyhow::bail!(
            "downloading {asset_name} failed with HTTP {}",
            resp.status().as_u16()
        );
    }
    if let Some(len) = resp.content_length()
        && len > MAX_ARCHIVE_BYTES
    {
        anyhow::bail!("{asset_name} exceeds maximum allowed size ({len} bytes)");
    }

    let mut file = std::fs::File::create(&archive_path)
        .with_context(|| format!("cannot write {}", archive_path.display()))?;
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    while let Some(chunk) = resp
        .chunk()
        .await
        .with_context(|| format!("network stream interrupted while downloading {asset_name}"))?
    {
        total = total.saturating_add(chunk.len() as u64);
        if total > MAX_ARCHIVE_BYTES {
            drop(file);
            let _ = std::fs::remove_file(&archive_path);
            anyhow::bail!("{asset_name} exceeded maximum allowed size");
        }
        hasher.update(&chunk);
        file.write_all(&chunk)
            .with_context(|| format!("cannot write {}", archive_path.display()))?;
    }
    file.sync_all()
        .with_context(|| format!("cannot flush {}", archive_path.display()))?;
    drop(file);

    let actual_hex = hex::encode(hasher.finalize());
    if actual_hex != expected_hex {
        let _ = std::fs::remove_file(&archive_path);
        anyhow::bail!(
            "SHA-256 verification failed for {asset_name}: expected {expected_hex}, got {actual_hex}"
        );
    }
    Ok(archive_path)
}

/// Downloads, verifies SHA-256, extracts, smoke-tests, and atomically replaces
/// `target_exe` (or its `.app` bundle on macOS).
pub async fn download_and_replace(
    release: &ReleaseInfo,
    kind: InstallKind,
    target_exe: &Path,
) -> anyhow::Result<()> {
    if !kind.supports_binary_replace() {
        anyhow::bail!("in-place binary self-update is not supported for {kind:?} deployments");
    }
    let work_dir = make_temp_work_dir()?;
    let _cleanup = TempDirGuard(work_dir.clone());
    let client = http_client()?;
    let archive = download_verified_asset(&client, release, &work_dir).await?;
    let extract_dir = work_dir.join("extracted");
    std::fs::create_dir_all(&extract_dir)?;

    #[cfg(target_os = "macos")]
    if kind == InstallKind::MacosApp {
        let bundle = find_macos_app_bundle(target_exe)
            .ok_or_else(|| anyhow::anyhow!("cannot locate enclosing .app bundle"))?;
        return tokio::task::spawn_blocking(move || apply_macos_dmg_update(&archive, &bundle))
            .await
            .context("macOS bundle update worker panicked")?;
    }

    let target = target_exe
        .canonicalize()
        .unwrap_or_else(|_| target_exe.to_path_buf());
    tokio::task::spawn_blocking(move || apply_archive_to_binary(&archive, &extract_dir, &target))
        .await
        .context("binary update worker panicked")?
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn make_temp_work_dir() -> anyhow::Result<PathBuf> {
    let base = std::env::temp_dir();
    for attempt in 0..32u32 {
        let candidate = base.join(format!(
            "palveni-node-update-{}-{}-{}",
            std::process::id(),
            unix_now(),
            attempt
        ));
        match std::fs::create_dir(&candidate) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    let _ = std::fs::set_permissions(
                        &candidate,
                        std::fs::Permissions::from_mode(0o700),
                    );
                }
                return Ok(candidate);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(err).with_context(|| format!("cannot create {}", candidate.display()));
            }
        }
    }
    anyhow::bail!("cannot allocate a temporary update directory")
}

fn find_file_recursive(root: &Path, file_name: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if let Ok(ft) = entry.file_type() {
            if ft.is_file() && entry.file_name() == file_name {
                return Some(path);
            }
            if ft.is_dir()
                && let Some(found) = find_file_recursive(&path, file_name)
            {
                return Some(found);
            }
        }
    }
    None
}

fn verify_extracted_binary(bin: &Path) -> anyhow::Result<()> {
    let output = std::process::Command::new(bin)
        .arg("--version")
        .output()
        .with_context(|| format!("new binary {} failed to execute", bin.display()))?;
    if !output.status.success() {
        anyhow::bail!(
            "new binary {} exited with {} on --version",
            bin.display(),
            output.status
        );
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.contains("palveni-node") {
        anyhow::bail!("unexpected --version output from {}", bin.display());
    }
    Ok(())
}

#[cfg(unix)]
fn apply_archive_to_binary(
    archive: &Path,
    extract_dir: &Path,
    target_exe: &Path,
) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    let status = std::process::Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(extract_dir)
        .status()
        .context("cannot run `tar` to unpack update archive")?;
    if !status.success() {
        anyhow::bail!("`tar -xzf` failed with {status}");
    }

    let extracted_bin = find_file_recursive(extract_dir, "palveni-node")
        .ok_or_else(|| anyhow::anyhow!("update archive did not contain `palveni-node`"))?;
    std::fs::set_permissions(&extracted_bin, std::fs::Permissions::from_mode(0o755))?;
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("xattr")
            .args(["-d", "com.apple.quarantine"])
            .arg(&extracted_bin)
            .output();
    }
    verify_extracted_binary(&extracted_bin)?;

    let parent = target_exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!("invalid target binary path {}", target_exe.display()))?;
    let staged = parent.join(format!(".palveni-node.new.{}", std::process::id()));
    let _ = std::fs::remove_file(&staged);
    {
        let mut src = std::fs::File::open(&extracted_bin)?;
        let mut dst = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
            .with_context(|| {
                format!(
                    "cannot write to {} (try running with sudo)",
                    parent.display()
                )
            })?;
        std::io::copy(&mut src, &mut dst)?;
        dst.set_permissions(std::fs::Permissions::from_mode(0o755))?;
        dst.sync_all()?;
    }
    if let Err(err) = std::fs::rename(&staged, target_exe) {
        let _ = std::fs::remove_file(&staged);
        return Err(err).with_context(|| format!("cannot replace {}", target_exe.display()));
    }
    Ok(())
}

#[cfg(windows)]
fn apply_archive_to_binary(
    archive: &Path,
    extract_dir: &Path,
    target_exe: &Path,
) -> anyhow::Result<()> {
    let tar_ok = std::process::Command::new("tar.exe")
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(extract_dir)
        .status()
        .is_ok_and(|st| st.success());
    if !tar_ok {
        let ps_cmd = format!(
            "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
            archive.display().to_string().replace('\'', "''"),
            extract_dir.display().to_string().replace('\'', "''"),
        );
        let status = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_cmd])
            .status()
            .context("cannot extract update .zip archive via tar.exe or PowerShell")?;
        if !status.success() {
            anyhow::bail!("PowerShell Expand-Archive failed with {status}");
        }
    }

    let extracted_node = find_file_recursive(extract_dir, "palveni-node.exe")
        .ok_or_else(|| anyhow::anyhow!("update archive did not contain `palveni-node.exe`"))?;
    verify_extracted_binary(&extracted_node)?;

    let target_dir = target_exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!("invalid target path {}", target_exe.display()))?;

    // Replace the primary CLI/engine binary first.
    replace_windows_file(&extracted_node, target_exe)?;

    // If sibling desktop executables live alongside `palveni-node.exe`, keep
    // them synchronized from the same release archive.
    if let Some(src_dir) = extracted_node.parent() {
        for companion in ["PalveniNode.exe", "paln.exe"] {
            let src_file = src_dir.join(companion);
            let dst_file = target_dir.join(companion);
            if src_file.is_file() && dst_file.exists() {
                replace_windows_file(&src_file, &dst_file)?;
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn replace_windows_file(src: &Path, dst: &Path) -> anyhow::Result<()> {
    let parent = dst
        .parent()
        .ok_or_else(|| anyhow::anyhow!("invalid destination {}", dst.display()))?;
    let name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "palveni-node.exe".to_owned());
    let staged = parent.join(format!(".{name}.new.{}", std::process::id()));
    let old = parent.join(format!("{name}.old"));

    let _ = std::fs::remove_file(&staged);
    std::fs::copy(src, &staged)
        .with_context(|| format!("cannot write staged binary {}", staged.display()))?;

    let _ = std::fs::remove_file(&old);
    let moved_old = if dst.exists() {
        std::fs::rename(dst, &old)
            .with_context(|| format!("cannot move running binary {} aside", dst.display()))?;
        true
    } else {
        false
    };

    if let Err(err) = std::fs::rename(&staged, dst) {
        let _ = std::fs::remove_file(&staged);
        if moved_old {
            let _ = std::fs::rename(&old, dst);
        }
        return Err(err).with_context(|| format!("cannot install updated {}", dst.display()));
    }
    // Succeeds immediately if `old` is not currently executing; otherwise
    // `cleanup_stale_files()` deletes it on the next startup.
    let _ = std::fs::remove_file(&old);
    Ok(())
}

#[cfg(target_os = "macos")]
fn apply_macos_dmg_update(dmg_path: &Path, target_bundle: &Path) -> anyhow::Result<()> {
    let parent = target_bundle.parent().ok_or_else(|| {
        anyhow::anyhow!("invalid app bundle location {}", target_bundle.display())
    })?;
    let mount_dir = dmg_path
        .parent()
        .unwrap_or_else(|| Path::new("/tmp"))
        .join("dmg-mnt");
    std::fs::create_dir_all(&mount_dir)?;

    let attach = std::process::Command::new("/usr/bin/hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
        .arg(&mount_dir)
        .arg(dmg_path)
        .output()
        .context("cannot run hdiutil to mount update DMG")?;
    if !attach.status.success() {
        anyhow::bail!(
            "hdiutil attach failed: {}",
            String::from_utf8_lossy(&attach.stderr).trim()
        );
    }

    struct DetachGuard(PathBuf);
    impl Drop for DetachGuard {
        fn drop(&mut self) {
            let _ = std::process::Command::new("/usr/bin/hdiutil")
                .args(["detach", "-force", "-quiet"])
                .arg(&self.0)
                .status();
        }
    }
    let _detach = DetachGuard(mount_dir.clone());

    let mounted_app = mount_dir.join("Palveni Node.app");
    if !mounted_app.join("Contents/MacOS/PalveniNode").is_file() {
        anyhow::bail!("update DMG does not contain a valid `Palveni Node.app`");
    }

    let pid = std::process::id();
    let staged_app = parent.join(format!(".Palveni Node.app.new.{pid}"));
    let old_app = parent.join(format!(".Palveni Node.app.old.{pid}"));
    let _ = std::fs::remove_dir_all(&staged_app);
    let _ = std::fs::remove_dir_all(&old_app);

    let ditto = std::process::Command::new("/usr/bin/ditto")
        .arg(&mounted_app)
        .arg(&staged_app)
        .output()
        .context("cannot copy updated app bundle with ditto")?;
    if !ditto.status.success() {
        let _ = std::fs::remove_dir_all(&staged_app);
        anyhow::bail!(
            "cannot stage updated app in {}: {}",
            parent.display(),
            String::from_utf8_lossy(&ditto.stderr).trim()
        );
    }

    let _ = std::process::Command::new("/usr/bin/xattr")
        .arg("-cr")
        .arg(&staged_app)
        .output();

    let verify = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&staged_app)
        .output()
        .context("cannot verify code signature of updated app bundle")?;
    if !verify.status.success() {
        let _ = std::fs::remove_dir_all(&staged_app);
        anyhow::bail!(
            "updated app bundle failed signature verification: {}",
            String::from_utf8_lossy(&verify.stderr).trim()
        );
    }

    let had_existing = target_bundle.exists();
    if had_existing {
        std::fs::rename(target_bundle, &old_app).with_context(|| {
            format!(
                "cannot replace {} (check Applications folder permissions)",
                target_bundle.display()
            )
        })?;
    }
    if let Err(err) = std::fs::rename(&staged_app, target_bundle) {
        let _ = std::fs::remove_dir_all(&staged_app);
        if had_existing {
            let _ = std::fs::rename(&old_app, target_bundle);
        }
        return Err(err)
            .with_context(|| format!("cannot activate updated {}", target_bundle.display()));
    }
    let _ = std::fs::remove_dir_all(&old_app);
    Ok(())
}

/// How a running node daemon was restarted after an out-of-process CLI / TUI
/// binary upgrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceRestart {
    Systemd,
    Launchd,
    LocalDaemon,
    NotRunning,
}

#[cfg(feature = "cli")]
pub async fn restart_running_service(data_dir: &Path) -> anyhow::Result<ServiceRestart> {
    #[cfg(target_os = "linux")]
    {
        let active = std::process::Command::new("systemctl")
            .args(["is-active", "--quiet", "palveni-node"])
            .status()
            .is_ok_and(|st| st.success());
        if active {
            let status = std::process::Command::new("systemctl")
                .args(["restart", "palveni-node"])
                .status()
                .context("cannot run `systemctl restart palveni-node`")?;
            if !status.success() {
                anyhow::bail!("`systemctl restart palveni-node` failed ({status})");
            }
            return Ok(ServiceRestart::Systemd);
        }
    }

    #[cfg(target_os = "macos")]
    {
        let label = format!("system/{}", crate::autostart::LABEL);
        let loaded = Path::new(crate::autostart::PLIST).exists()
            && std::process::Command::new("launchctl")
                .args(["print", &label])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|st| st.success());
        if loaded {
            let status = std::process::Command::new("launchctl")
                .args(["kickstart", "-k", &label])
                .status()
                .context("cannot restart launchd daemon com.palveni.node")?;
            if !status.success() {
                anyhow::bail!("`launchctl kickstart -k {label}` failed ({status})");
            }
            return Ok(ServiceRestart::Launchd);
        }
    }

    let client = crate::local::LocalClient::new(data_dir);
    match client
        .call::<_, serde_json::Value>(
            hyper::Method::POST,
            "/v1/update/restart",
            Some(&serde_json::json!({})),
        )
        .await
    {
        Ok(_) => Ok(ServiceRestart::LocalDaemon),
        Err(crate::local::LocalError::NotRunning(_)) => Ok(ServiceRestart::NotRunning),
        Err(err) => Err(err.into()),
    }
}

/// Replaces the current process image (`exec` on Unix, detached spawn on
/// Windows) after all listeners and sockets have already been closed.
pub fn reexec_current_process() -> anyhow::Result<()> {
    let exe = std::env::current_exe().context("cannot determine current executable path")?;
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let err = std::process::Command::new(&exe).args(&args).exec();
        Err(err).with_context(|| format!("cannot re-exec {}", exe.display()))
    }
    #[cfg(windows)]
    {
        std::process::Command::new(&exe)
            .args(&args)
            .spawn()
            .with_context(|| format!("cannot respawn {}", exe.display()))?;
        Ok(())
    }
}

// ------------------------------------------------------------------ manager

struct ManagerState {
    config: UpdateConfig,
    target_exe: Option<PathBuf>,
    view: UpdateView,
    latest: Option<ReleaseInfo>,
}

/// Shared stateful update coordinator embedded inside [`crate::host::NodeHost`].
#[derive(Clone)]
pub struct UpdateManager {
    state: Arc<Mutex<ManagerState>>,
    gate: Arc<tokio::sync::Mutex<()>>,
}

impl UpdateManager {
    pub fn new(config: UpdateConfig) -> Self {
        let target_exe = std::env::current_exe().ok();
        let kind = detect_install_kind(target_exe.as_deref());
        let can_self_update = target_exe
            .as_deref()
            .is_some_and(|path| can_replace_target(kind, path));
        let manual_command = manual_command_for(kind, can_self_update);
        let view = UpdateView {
            current_version: env!("CARGO_PKG_VERSION").to_owned(),
            latest_version: None,
            update_available: false,
            release_url: None,
            asset_name: None,
            asset_url: None,
            install_kind: kind,
            can_self_update,
            auto_update: config.auto,
            checking: false,
            applying: false,
            last_checked_at: None,
            last_error: None,
            pending_restart_version: None,
            manual_command,
        };
        Self {
            state: Arc::new(Mutex::new(ManagerState {
                config,
                target_exe,
                view,
                latest: None,
            })),
            gate: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub fn view(&self) -> UpdateView {
        lock_mutex(&self.state).view.clone()
    }

    pub fn config(&self) -> UpdateConfig {
        lock_mutex(&self.state).config.clone()
    }

    pub fn set_auto_update(&self, auto: bool) {
        let mut inner = lock_mutex(&self.state);
        inner.config.auto = auto;
        inner.view.auto_update = auto;
    }

    pub async fn check(&self) -> Result<UpdateView, String> {
        let _guard = self.gate.lock().await;
        self.check_locked().await
    }

    async fn check_locked(&self) -> Result<UpdateView, String> {
        let (api_url, kind, current) = {
            let mut inner = lock_mutex(&self.state);
            inner.view.checking = true;
            inner.view.last_error = None;
            (
                inner.config.effective_api_url(),
                inner.view.install_kind,
                inner.view.current_version.clone(),
            )
        };

        let result = fetch_latest_release(&api_url, kind).await;
        let mut inner = lock_mutex(&self.state);
        inner.view.checking = false;
        inner.view.last_checked_at = Some(unix_now());

        match result {
            Ok(info) => {
                let newer = is_newer_version(&current, &info.version)
                    && inner.view.pending_restart_version.as_deref() != Some(info.version.as_str());
                inner.view.latest_version = Some(info.version.clone());
                inner.view.update_available = newer;
                inner.view.release_url = info.release_url.clone();
                inner.view.asset_name = info.asset_name.clone();
                inner.view.asset_url = info.asset_url.clone();
                inner.view.last_error = None;
                inner.latest = Some(info);
                Ok(inner.view.clone())
            }
            Err(err) => {
                let msg = format!("{err:#}");
                inner.view.last_error = Some(msg.clone());
                Err(msg)
            }
        }
    }

    /// Checks for an update if needed, verifies `SHA256SUMS`, and replaces the
    /// installed binary/bundle in place. Caller decides when to restart.
    pub async fn apply(&self) -> Result<UpdateView, String> {
        let _guard = self.gate.lock().await;
        {
            let inner = lock_mutex(&self.state);
            if !inner.view.can_self_update {
                let reason = match inner.view.manual_command.as_deref() {
                    Some(cmd) => format!("automatic replacement is unavailable here; run `{cmd}`"),
                    None => {
                        "in-place self-update is not available for this installation".to_owned()
                    }
                };
                return Err(reason);
            }
        }

        // Refresh metadata first so we always pull the freshest release & checksums.
        let _ = self.check_locked().await?;

        let (release, kind, target_exe) = {
            let mut inner = lock_mutex(&self.state);
            if !inner.view.update_available {
                return Ok(inner.view.clone());
            }
            let Some(release) = inner.latest.clone() else {
                return Err("no release metadata available".to_owned());
            };
            let Some(exe) = inner.target_exe.clone() else {
                return Err("cannot determine current executable path".to_owned());
            };
            inner.view.applying = true;
            inner.view.last_error = None;
            (release, inner.view.install_kind, exe)
        };

        let applied = download_and_replace(&release, kind, &target_exe).await;
        let mut inner = lock_mutex(&self.state);
        inner.view.applying = false;
        match applied {
            Ok(()) => {
                inner.view.pending_restart_version = Some(release.version);
                inner.view.update_available = false;
                inner.view.last_error = None;
                Ok(inner.view.clone())
            }
            Err(err) => {
                let msg = format!("{err:#}");
                inner.view.last_error = Some(msg.clone());
                Err(msg)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::Router;
    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::get;

    use super::*;

    #[test]
    fn compares_semantic_versions_strictly() {
        assert_eq!(parse_semver("v0.2.8"), Some((0, 2, 8)));
        assert_eq!(parse_semver("0.10.1-rc1"), Some((0, 10, 1)));
        assert!(is_newer_version("0.2.8", "0.2.9"));
        assert!(is_newer_version("0.2.9", "0.10.0"));
        assert!(!is_newer_version("0.2.8", "0.2.8"));
        assert!(!is_newer_version("0.2.9", "0.2.8"));
    }

    #[test]
    fn matches_platform_assets_and_checksums() {
        let ver = "0.3.0";
        let assets = vec![
            GithubAsset {
                name: format!("palveni-node-{ver}-linux-x86_64.tar.gz"),
                browser_download_url: "https://example.com/linux-x64.tar.gz".into(),
            },
            GithubAsset {
                name: format!("palveni-node-{ver}-macos-universal.dmg"),
                browser_download_url: "https://example.com/macos.dmg".into(),
            },
            GithubAsset {
                name: format!("palveni-node-{ver}-macos-universal.tar.gz"),
                browser_download_url: "https://example.com/macos.tar.gz".into(),
            },
            GithubAsset {
                name: format!("palveni-node-{ver}-windows-x86_64.zip"),
                browser_download_url: "https://example.com/win.zip".into(),
            },
            GithubAsset {
                name: format!("PalveniNode-x86_64-{ver}-3000.spk"),
                browser_download_url: "https://example.com/dsm.spk".into(),
            },
            GithubAsset {
                name: format!("palveninode_{ver}_arm.fpk"),
                browser_download_url: "https://example.com/fnos.fpk".into(),
            },
        ];

        assert_eq!(
            select_asset(InstallKind::Systemd, "linux", "x86_64", ver, &assets)
                .map(|a| a.name.as_str()),
            Some("palveni-node-0.3.0-linux-x86_64.tar.gz")
        );
        assert_eq!(
            select_asset(InstallKind::MacosApp, "macos", "aarch64", ver, &assets)
                .map(|a| a.name.as_str()),
            Some("palveni-node-0.3.0-macos-universal.dmg")
        );
        assert_eq!(
            select_asset(InstallKind::Launchd, "macos", "aarch64", ver, &assets)
                .map(|a| a.name.as_str()),
            Some("palveni-node-0.3.0-macos-universal.tar.gz")
        );
        assert_eq!(
            select_asset(InstallKind::WindowsApp, "windows", "x86_64", ver, &assets)
                .map(|a| a.name.as_str()),
            Some("palveni-node-0.3.0-windows-x86_64.zip")
        );
        assert_eq!(
            select_asset(InstallKind::Synology, "linux", "x86_64", ver, &assets)
                .map(|a| a.name.as_str()),
            Some("PalveniNode-x86_64-0.3.0-3000.spk")
        );
        assert_eq!(
            select_asset(InstallKind::Fnos, "linux", "aarch64", ver, &assets)
                .map(|a| a.name.as_str()),
            Some("palveninode_0.3.0_arm.fpk")
        );

        let sums = "\
e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  palveni-node-0.3.0-linux-x86_64.tar.gz
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef *palveni-node-0.3.0-windows-x86_64.zip
";
        assert_eq!(
            lookup_sha256(sums, "palveni-node-0.3.0-linux-x86_64.tar.gz"),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        assert_eq!(
            lookup_sha256(sums, "palveni-node-0.3.0-windows-x86_64.zip"),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(lookup_sha256(sums, "missing.tar.gz"), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn verifies_sha256_rejects_tampering_and_atomically_replaces_binary() {
        use std::os::unix::fs::PermissionsExt as _;

        let temp = tempfile::tempdir().unwrap();
        let pkg_dir = temp.path().join("palveni-node-9.9.9-test");
        std::fs::create_dir_all(&pkg_dir).unwrap();

        let new_script = pkg_dir.join("palveni-node");
        std::fs::write(
            &new_script,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"palveni-node 9.9.9\"; exit 0; fi\necho \"NEW-9.9.9\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&new_script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let archive_name = if cfg!(target_os = "macos") {
            "palveni-node-9.9.9-macos-universal.tar.gz"
        } else {
            "palveni-node-9.9.9-linux-x86_64.tar.gz"
        };
        let archive_path = temp.path().join(archive_name);
        let tar_st = std::process::Command::new("tar")
            .arg("-czf")
            .arg(&archive_path)
            .arg("-C")
            .arg(temp.path())
            .arg("palveni-node-9.9.9-test")
            .status()
            .unwrap();
        assert!(tar_st.success());

        let archive_bytes = std::fs::read(&archive_path).unwrap();
        let digest = hex::encode(Sha256::digest(&archive_bytes));

        #[derive(Clone)]
        struct MockState {
            base_url: String,
            archive_name: String,
            archive_bytes: Vec<u8>,
            checksum_line: String,
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}");

        let good_state = Arc::new(Mutex::new(MockState {
            base_url: base_url.clone(),
            archive_name: archive_name.to_owned(),
            archive_bytes: archive_bytes.clone(),
            checksum_line: format!(
                "0000000000000000000000000000000000000000000000000000000000000000  {archive_name}\n"
            ),
        }));

        let shared = good_state.clone();
        let app = Router::new()
            .route(
                "/releases/latest",
                get(|State(st): State<Arc<Mutex<MockState>>>| async move {
                    let s = lock_mutex(&st).clone();
                    axum::Json(serde_json::json!({
                        "tag_name": "v9.9.9",
                        "html_url": format!("{}/tag/v9.9.9", s.base_url),
                        "draft": false,
                        "prerelease": false,
                        "assets": [
                            {
                                "name": s.archive_name,
                                "browser_download_url": format!("{}/download/pkg.tar.gz", s.base_url),
                            },
                            {
                                "name": "SHA256SUMS",
                                "browser_download_url": format!("{}/download/SHA256SUMS", s.base_url),
                            }
                        ]
                    }))
                }),
            )
            .route(
                "/download/SHA256SUMS",
                get(|State(st): State<Arc<Mutex<MockState>>>| async move {
                    let line = lock_mutex(&st).checksum_line.clone();
                    (StatusCode::OK, line).into_response()
                }),
            )
            .route(
                "/download/pkg.tar.gz",
                get(|State(st): State<Arc<Mutex<MockState>>>| async move {
                    let bytes = lock_mutex(&st).archive_bytes.clone();
                    (StatusCode::OK, bytes).into_response()
                }),
            )
            .with_state(shared);

        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let target_bin = temp.path().join("installed").join("palveni-node");
        std::fs::create_dir_all(target_bin.parent().unwrap()).unwrap();
        std::fs::write(&target_bin, "#!/bin/sh\necho OLD\n").unwrap();
        std::fs::set_permissions(&target_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        let release = fetch_latest_release_for(
            &format!("{base_url}/releases/latest"),
            InstallKind::Standalone,
            if cfg!(target_os = "macos") {
                "macos"
            } else {
                "linux"
            },
            "x86_64",
        )
        .await
        .unwrap();
        assert_eq!(release.version, "9.9.9");

        // 1. Tampered SHA256SUMS MUST fail closed without modifying target_bin.
        let bad = download_and_replace(&release, InstallKind::Standalone, &target_bin).await;
        assert!(bad.is_err());
        assert!(format!("{:#}", bad.unwrap_err()).contains("SHA-256 verification failed"));
        let still_old = std::process::Command::new(&target_bin).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&still_old.stdout).trim(), "OLD");

        // 2. Correct SHA256SUMS succeeds and atomically swaps target_bin.
        lock_mutex(&good_state).checksum_line = format!("{digest}  {archive_name}\n");
        download_and_replace(&release, InstallKind::Standalone, &target_bin)
            .await
            .unwrap();
        let updated_out = std::process::Command::new(&target_bin).output().unwrap();
        assert_eq!(
            String::from_utf8_lossy(&updated_out.stdout).trim(),
            "NEW-9.9.9"
        );

        server.abort();
    }
}
