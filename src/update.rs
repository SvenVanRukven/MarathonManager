//! Check GitHub Releases and replace a packaged install.
//!
//! The desk tries the public API first. If GitHub refuses that lookup, it
//! retries with a token from the environment, the local config file, or
//! `gh auth token` when the GitHub CLI is signed in.

use std::env;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, USER_AGENT};
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

const REPO: &str = "SvenVanRukven/MarathonManager";
const API: &str = "https://api.github.com";
const MAX_DOWNLOAD: u64 = 200 * 1024 * 1024;
const PACKAGE_ROOT: &str = "marathon-manager";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableUpdate {
    pub version: String,
    pub notes: String,
    asset_url: String,
    asset_name: String,
    asset_size: u64,
    checksum_url: String,
}

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("{0}")]
    Message(String),
}

impl From<io::Error> for UpdateError {
    fn from(error: io::Error) -> Self {
        Self::Message(format!("Bestand bijwerken mislukt: {error}"))
    }
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn packaged_install() -> Option<PathBuf> {
    if flatpak_install() {
        return None;
    }
    let exe = env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    packaged_dir(&dir).then_some(dir)
}

pub fn flatpak_install() -> bool {
    env::var_os("FLATPAK_ID").is_some()
}

pub fn can_self_update() -> bool {
    packaged_install().is_some() || flatpak_install()
}

fn packaged_dir(dir: &Path) -> bool {
    dir.join("README.md").is_file() && !dir.join("Cargo.toml").is_file()
}

fn update_unavailable_message() -> String {
    "Deze start komt uit de broncode. Werk bij met git, niet met de GitHub-release.".into()
}

pub fn token_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("github.token"))
}

fn config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        env::var_os("APPDATA").map(|appdata| PathBuf::from(appdata).join("marathon-manager"))
    }
    #[cfg(not(windows))]
    {
        env::var_os("XDG_CONFIG_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .map(|config| config.join("marathon-manager"))
    }
}

pub async fn check_for_update() -> Result<Option<AvailableUpdate>, UpdateError> {
    check_for_update_at(&api_base()?).await
}

async fn check_for_update_at(api: &Url) -> Result<Option<AvailableUpdate>, UpdateError> {
    let client = client()?;
    let release = latest_release(&client, api).await?;
    let version = parse_version(&release.tag_name).ok_or_else(|| {
        UpdateError::Message(format!(
            "GitHub-release {} heeft geen versienummer.",
            release.tag_name
        ))
    })?;
    let current = parse_version(current_version()).expect("package version");
    if version <= current {
        return Ok(None);
    }
    let asset_name = asset_name(&version_text(version));
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == asset_name)
        .ok_or_else(|| {
            UpdateError::Message(format!(
                "Release {} heeft geen pakket {}.",
                version_text(version),
                asset_name
            ))
        })?;
    let checksum = release
        .assets
        .iter()
        .find(|asset| asset.name == "SHA256SUMS")
        .ok_or_else(|| {
            UpdateError::Message(format!(
                "Release {} mist SHA256SUMS.",
                version_text(version)
            ))
        })?;
    Ok(Some(AvailableUpdate {
        version: version_text(version),
        notes: release.body.unwrap_or_default(),
        asset_url: asset.url.clone(),
        asset_name,
        asset_size: asset.size,
        checksum_url: checksum.url.clone(),
    }))
}

pub async fn stage_update(update: &AvailableUpdate) -> Result<PathBuf, UpdateError> {
    if flatpak_install() {
        return stage_flatpak(update).await;
    }
    let install =
        packaged_install().ok_or_else(|| UpdateError::Message(update_unavailable_message()))?;
    let client = client()?;
    let sums = download(&client, &update.checksum_url, 64 * 1024).await?;
    let expected = checksum_for(&sums, &update.asset_name).ok_or_else(|| {
        UpdateError::Message(format!("SHA256SUMS noemt {} niet.", update.asset_name))
    })?;
    if update.asset_size == 0 || update.asset_size > MAX_DOWNLOAD {
        return Err(UpdateError::Message(
            "Het updatepakket heeft een ongeldige grootte.".into(),
        ));
    }
    let bytes = download(&client, &update.asset_url, update.asset_size).await?;
    if sha256_hex(&bytes) != expected {
        return Err(UpdateError::Message(
            "De download komt niet overeen met de checksum van de release.".into(),
        ));
    }
    let staging = env::temp_dir().join(format!(
        "marathon-manager-update-{}-{}",
        update.version,
        std::process::id()
    ));
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    let payload = staging.join("payload");
    extract_package(&bytes, &payload)?;
    let helper = payload.join(binary_name());
    if !helper.is_file() {
        return Err(UpdateError::Message(
            "Het updatepakket bevat het programma niet.".into(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o755))?;
    }
    let _ = install;
    Ok(payload)
}

async fn stage_flatpak(update: &AvailableUpdate) -> Result<PathBuf, UpdateError> {
    let client = client()?;
    let sums = download(&client, &update.checksum_url, 64 * 1024).await?;
    let expected = checksum_for(&sums, &update.asset_name).ok_or_else(|| {
        UpdateError::Message(format!("SHA256SUMS noemt {} niet.", update.asset_name))
    })?;
    if update.asset_size == 0 || update.asset_size > MAX_DOWNLOAD {
        return Err(UpdateError::Message(
            "Het updatepakket heeft een ongeldige grootte.".into(),
        ));
    }
    let bytes = download(&client, &update.asset_url, update.asset_size).await?;
    if sha256_hex(&bytes) != expected {
        return Err(UpdateError::Message(
            "De download komt niet overeen met de checksum van de release.".into(),
        ));
    }
    let dir = flatpak_update_dir()?;
    fs::create_dir_all(&dir)?;
    let bundle = dir.join(&update.asset_name);
    fs::write(&bundle, bytes)?;
    Ok(bundle)
}

fn flatpak_update_dir() -> Result<PathBuf, UpdateError> {
    let cache = env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .ok_or_else(|| UpdateError::Message("Geen cachemap voor de Flatpak-update.".into()))?;
    Ok(cache.join("marathon-manager"))
}

fn install_flatpak(bundle: &Path) -> Result<(), UpdateError> {
    let app =
        env::var("FLATPAK_ID").unwrap_or_else(|_| "io.github.svenvanrukven.MarathonManager".into());
    let bundle = bundle.to_str().ok_or_else(|| {
        UpdateError::Message("Het Flatpak-bestand heeft een ongeldig pad.".into())
    })?;
    if flatpak_user_install(&app) {
        host_flatpak(flatpak_user_bundle_args(bundle)).map_err(|error| {
            UpdateError::Message(format!("De Flatpak kon niet worden geïnstalleerd: {error}"))
        })?;
    } else {
        install_system_flatpak(bundle)?;
    }
    host_spawn_app(&app)?;
    Ok(())
}

fn flatpak_user_install(app: &str) -> bool {
    if let Some(user) = running_flatpak_is_user() {
        return user;
    }
    if host_flatpak(["info", "--user", app]).is_ok() {
        return true;
    }
    host_flatpak(["info", "--system", app]).is_err()
}

fn running_flatpak_is_user() -> Option<bool> {
    let info = fs::read_to_string("/.flatpak-info").ok()?;
    flatpak_info_is_user(&info)
}

fn flatpak_info_is_user(info: &str) -> Option<bool> {
    let path = info
        .lines()
        .find_map(|line| line.strip_prefix("app-path="))?;
    Some(!path.starts_with("/var/lib/flatpak/"))
}

fn flatpak_user_bundle_args(bundle: &str) -> [&str; 6] {
    [
        "install",
        "--user",
        "--bundle",
        "--noninteractive",
        "-y",
        bundle,
    ]
}

fn flatpak_system_bundle_args(bundle: &str) -> [&str; 8] {
    [
        "pkexec",
        "flatpak",
        "install",
        "--system",
        "--bundle",
        "--noninteractive",
        "-y",
        bundle,
    ]
}

fn install_system_flatpak(bundle: &str) -> Result<(), UpdateError> {
    // Flatpak 1.18 treats --noninteractive and -y as "do not ask polkit".
    // A desktop desk has no terminal, so a system bundle cannot raise that
    // password prompt itself. pkexec asks the session agent, then installs
    // as root.
    if host_command(["pkexec", "--version"]).is_err() {
        return Err(UpdateError::Message(
            "Deze Flatpak is systeembreed geïnstalleerd. Bijwerken vraagt beheerdersrechten, maar pkexec ontbreekt.".into(),
        ));
    }
    match host_command_status(flatpak_system_bundle_args(bundle)) {
        Ok(()) => Ok(()),
        Err((126, _)) => Err(UpdateError::Message(
            "De Flatpak-update is geannuleerd. Bevestig het beheerderswachtwoord om deze systeembreed geïnstalleerde desk bij te werken.".into(),
        )),
        Err((127, detail)) => Err(UpdateError::Message(format!(
            "Beheerdersrechten voor de Flatpak-update zijn niet gegeven. {detail}"
        ))),
        Err((_, detail)) => Err(UpdateError::Message(format!(
            "De Flatpak kon niet worden geïnstalleerd: {detail}"
        ))),
    }
}

fn host_flatpak<I, S>(args: I) -> Result<(), String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut command = vec!["flatpak".to_string()];
    command.extend(args.into_iter().map(|arg| arg.as_ref().to_string()));
    host_command(command)
}

fn host_command<I, S>(args: I) -> Result<(), String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    host_command_status(args).map_err(|(_, detail)| detail)
}

fn host_command_status<I, S>(args: I) -> Result<(), (i32, String)>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut command = Command::new("flatpak-spawn");
    command.arg("--host");
    for arg in args {
        command.arg(arg.as_ref());
    }
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|error| (-1, error.to_string()))?;
    if output.status.success() {
        Ok(())
    } else {
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.trim();
        let detail = if detail.is_empty() {
            "flatpak gaf geen uitleg.".into()
        } else {
            detail.to_string()
        };
        Err((output.status.code().unwrap_or(-1), detail))
    }
}

fn host_spawn_app(app: &str) -> Result<(), UpdateError> {
    Command::new("flatpak-spawn")
        .args(["--host", "flatpak", "run", app])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| {
            UpdateError::Message(format!("De bijgewerkte Flatpak kon niet starten: {error}"))
        })?;
    Ok(())
}

pub fn launch_replacement(payload: &Path) -> Result<(), UpdateError> {
    if flatpak_install() {
        return install_flatpak(payload);
    }
    let install =
        packaged_install().ok_or_else(|| UpdateError::Message(update_unavailable_message()))?;
    let helper = payload.join(binary_name());
    Command::new(&helper)
        .args([
            "--apply-update",
            &std::process::id().to_string(),
            &payload.display().to_string(),
            &install.display().to_string(),
        ])
        .current_dir(payload)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| UpdateError::Message(format!("Kan de update niet starten: {error}")))?;
    Ok(())
}

pub fn apply_update(pid: u32, payload: &Path, install: &Path) -> Result<(), UpdateError> {
    if !packaged_dir(install) {
        return Err(UpdateError::Message(
            "De update vervangt alleen een uitgepakte MarathonManager-map.".into(),
        ));
    }
    if !payload.join(binary_name()).is_file() || !payload.join("README.md").is_file() {
        return Err(UpdateError::Message(
            "De uitgepakte update is onvolledig.".into(),
        ));
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    while process_alive(pid) {
        if Instant::now() >= deadline {
            return Err(UpdateError::Message(
                "MarathonManager is niet afgesloten, de update is niet toegepast.".into(),
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    copy_payload(payload, install)?;
    let binary = install.join(binary_name());
    Command::new(&binary)
        .current_dir(install)
        .stdin(Stdio::null())
        .spawn()
        .map_err(|error| {
            UpdateError::Message(format!("Kan de bijgewerkte desk niet starten: {error}"))
        })?;
    Ok(())
}

fn copy_payload(payload: &Path, install: &Path) -> Result<(), UpdateError> {
    copy_dir(payload, payload, install)
}

fn copy_dir(root: &Path, dir: &Path, install: &Path) -> Result<(), UpdateError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err(UpdateError::Message(
                "Het updatepakket bevat een snelkoppeling.".into(),
            ));
        }
        let relative = path.strip_prefix(root).expect("payload child");
        if relative == Path::new(".env") {
            continue;
        }
        let target = install.join(relative);
        if meta.is_dir() {
            fs::create_dir_all(&target)?;
            copy_dir(root, &path, install)?;
        } else if meta.is_file() {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&path, &target)?;
            fs::set_permissions(&target, meta.permissions())?;
        }
    }
    Ok(())
}

fn extract_package(bytes: &[u8], payload: &Path) -> Result<(), UpdateError> {
    fs::create_dir_all(payload)?;
    let cursor = io::Cursor::new(bytes);
    let mut archive = ZipArchive::new(cursor)
        .map_err(|_| UpdateError::Message("Het updatepakket is geen geldig ZIP-bestand.".into()))?;
    let mut wrote_file = false;
    for index in 0..archive.len() {
        let mut file = archive.by_index(index).map_err(|_| {
            UpdateError::Message("Het updatepakket kan niet worden gelezen.".into())
        })?;
        if file.is_symlink() {
            return Err(UpdateError::Message(
                "Het updatepakket bevat een snelkoppeling.".into(),
            ));
        }
        let Some(enclosed) = file.enclosed_name() else {
            return Err(UpdateError::Message(
                "Het updatepakket bevat een onveilig pad.".into(),
            ));
        };
        let relative = strip_package_root(&enclosed)?;
        if relative.as_os_str().is_empty() {
            continue;
        }
        let target = payload.join(&relative);
        if file.is_dir() {
            fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut output = File::create(&target)?;
        io::copy(&mut file, &mut output)?;
        output.flush()?;
        #[cfg(unix)]
        if let Some(mode) = file.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target, fs::Permissions::from_mode(mode))?;
        }
        wrote_file = true;
    }
    if !wrote_file {
        return Err(UpdateError::Message("Het updatepakket is leeg.".into()));
    }
    Ok(())
}

fn strip_package_root(path: &Path) -> Result<PathBuf, UpdateError> {
    let mut parts = path.components();
    match parts.next() {
        Some(Component::Normal(name)) if name == PACKAGE_ROOT => {}
        _ => {
            return Err(UpdateError::Message(
                "Het updatepakket heeft niet de map marathon-manager.".into(),
            ))
        }
    }
    let mut relative = PathBuf::new();
    for part in parts {
        match part {
            Component::Normal(name) => relative.push(name),
            Component::CurDir => {}
            _ => {
                return Err(UpdateError::Message(
                    "Het updatepakket bevat een onveilig pad.".into(),
                ))
            }
        }
    }
    Ok(relative)
}

fn binary_name() -> &'static str {
    if cfg!(windows) {
        "marathon-manager.exe"
    } else {
        "marathon-manager"
    }
}

fn asset_name(version: &str) -> String {
    let platform = if cfg!(windows) {
        "windows-x64"
    } else {
        "linux-x64"
    };
    if flatpak_install() {
        format!("marathon-manager-{version}-linux-x64.flatpak")
    } else {
        format!("marathon-manager-{version}-{platform}.zip")
    }
}

pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let text = text.trim().strip_prefix('v').unwrap_or(text.trim());
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn version_text(version: (u64, u64, u64)) -> String {
    format!("{}.{}.{}", version.0, version.1, version.2)
}

pub fn checksum_for(sums: &[u8], name: &str) -> Option<String> {
    let text = std::str::from_utf8(sums).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let file = parts.next()?.trim_start_matches('*');
        if file == name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    url: String,
    size: u64,
}

async fn latest_release(client: &Client, api: &Url) -> Result<Release, UpdateError> {
    let url = api
        .join(&format!("repos/{REPO}/releases/latest"))
        .map_err(|_| UpdateError::Message("Ongeldige GitHub-URL.".into()))?;
    let token = github_token();
    let response = send(client, url.clone(), token.as_deref(), false).await?;
    let response = if matches!(
        response.status(),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
    ) && token.is_some()
    {
        send(client, url, token.as_deref(), true).await?
    } else {
        response
    };
    match response.status() {
        StatusCode::OK => response
            .json()
            .await
            .map_err(|_| UpdateError::Message("GitHub gaf een onleesbare release terug.".into())),
        StatusCode::NOT_FOUND | StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            if token.is_none() =>
        {
            Err(UpdateError::Message(private_repo_message()))
        }
        StatusCode::NOT_FOUND => Err(UpdateError::Message(
            "Er is nog geen GitHub-release.".into(),
        )),
        status => Err(UpdateError::Message(format!(
            "GitHub weigerde de releasecontrole ({status})."
        ))),
    }
}

async fn download(client: &Client, url: &str, limit: u64) -> Result<Vec<u8>, UpdateError> {
    let url =
        Url::parse(url).map_err(|_| UpdateError::Message("Ongeldige download-URL.".into()))?;
    if url.scheme() != "https" && url.scheme() != "http" {
        return Err(UpdateError::Message("Ongeldige download-URL.".into()));
    }
    let token = github_token();
    let mut response =
        send_download(client, url.clone(), token.as_deref(), token.is_some()).await?;
    if matches!(
        response.status(),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
    ) && token.is_some()
    {
        response = send_download(client, url, token.as_deref(), true).await?;
    }
    if !response.status().is_success() {
        return Err(UpdateError::Message(format!(
            "Downloaden van de release mislukte ({}).",
            response.status()
        )));
    }
    if response
        .content_length()
        .is_some_and(|length| length > limit || length > MAX_DOWNLOAD)
    {
        return Err(UpdateError::Message(
            "De download is groter dan verwacht.".into(),
        ));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|_| UpdateError::Message("De download werd onderbroken.".into()))?;
    if bytes.len() as u64 > limit || bytes.len() as u64 > MAX_DOWNLOAD {
        return Err(UpdateError::Message(
            "De download is groter dan verwacht.".into(),
        ));
    }
    Ok(bytes.to_vec())
}

async fn send_download(
    client: &Client,
    url: Url,
    token: Option<&str>,
    authorize: bool,
) -> Result<reqwest::Response, UpdateError> {
    send_with_accept(client, url, token, authorize, "application/octet-stream").await
}

async fn send(
    client: &Client,
    url: Url,
    token: Option<&str>,
    authorize: bool,
) -> Result<reqwest::Response, UpdateError> {
    send_with_accept(client, url, token, authorize, "application/vnd.github+json").await
}

async fn send_with_accept(
    client: &Client,
    url: Url,
    token: Option<&str>,
    authorize: bool,
    accept: &'static str,
) -> Result<reqwest::Response, UpdateError> {
    let mut request = client
        .get(url)
        .header(USER_AGENT, format!("MarathonManager/{}", current_version()))
        .header(ACCEPT, accept)
        .header("X-GitHub-Api-Version", "2022-11-28");
    if authorize {
        if let Some(token) = token {
            let mut value = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| {
                UpdateError::Message("De GitHub-token bevat ongeldige tekens.".into())
            })?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
    }
    request.send().await.map_err(|_| {
        UpdateError::Message("Kan GitHub niet bereiken. Controleer de internetverbinding.".into())
    })
}

fn client() -> Result<Client, UpdateError> {
    let mut headers = HeaderMap::new();
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/vnd.github+json"),
    );
    Client::builder()
        .default_headers(headers)
        .redirect(reqwest::redirect::Policy::limited(5))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|_| UpdateError::Message("Kan HTTPS niet initialiseren.".into()))
}

fn api_base() -> Result<Url, UpdateError> {
    let raw = env::var("MARATHON_UPDATE_API").unwrap_or_else(|_| API.to_string());
    let url = Url::parse(&raw).map_err(|_| UpdateError::Message("Ongeldige update-URL.".into()))?;
    if url.scheme() != "https" && !(url.scheme() == "http" && is_loopback(&url)) {
        return Err(UpdateError::Message(
            "De updatecontrole gebruikt alleen HTTPS, of HTTP op deze computer.".into(),
        ));
    }
    Ok(url)
}

fn is_loopback(url: &Url) -> bool {
    matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "::1"))
}

fn github_token() -> Option<String> {
    for key in ["MARATHON_GITHUB_TOKEN", "GITHUB_TOKEN"] {
        if let Ok(value) = env::var(key) {
            let value = value.trim().to_string();
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    if let Some(path) = token_path() {
        if let Ok(value) = fs::read_to_string(path) {
            let value = value.trim().to_string();
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    let output = Command::new("gh")
        .args(["auth", "token"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (!value.is_empty()).then_some(value)
}

fn private_repo_message() -> String {
    let path = token_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "de MarathonManager-configuratiemap".into());
    format!(
        "GitHub geeft de release niet vrij. Zet een token met alleen leesrecht in {path}, of meld je aan met gh."
    )
}

fn process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(windows)]
    {
        let output = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output();
        match output {
            Ok(output) => String::from_utf8_lossy(&output.stdout).contains(&pid.to_string()),
            Err(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    #[test]
    fn versions_compare_with_optional_v_prefix() {
        assert_eq!(parse_version("v0.6.10"), Some((0, 6, 10)));
        assert_eq!(parse_version("0.6.9"), Some((0, 6, 9)));
        assert!(parse_version("0.6.10") > parse_version("0.6.9"));
        assert_eq!(parse_version("0.6"), None);
        assert_eq!(parse_version("0.6.10-rc1"), None);
    }

    #[test]
    fn flatpak_info_detects_the_system_install() {
        let system = "\
[Instance]
app-path=/var/lib/flatpak/app/io.github.svenvanrukven.MarathonManager/x86_64/master/abc/files
";
        let user = "\
[Instance]
app-path=/home/sven/.local/share/flatpak/app/io.github.svenvanrukven.MarathonManager/x86_64/master/abc/files
";
        assert_eq!(flatpak_info_is_user(system), Some(false));
        assert_eq!(flatpak_info_is_user(user), Some(true));
        assert_eq!(flatpak_info_is_user("[Instance]\n"), None);
    }

    #[test]
    fn system_flatpak_updates_ask_pkexec() {
        assert_eq!(
            flatpak_user_bundle_args("/tmp/desk.flatpak"),
            [
                "install",
                "--user",
                "--bundle",
                "--noninteractive",
                "-y",
                "/tmp/desk.flatpak"
            ]
        );
        assert_eq!(
            flatpak_system_bundle_args("/tmp/desk.flatpak"),
            [
                "pkexec",
                "flatpak",
                "install",
                "--system",
                "--bundle",
                "--noninteractive",
                "-y",
                "/tmp/desk.flatpak"
            ]
        );
    }

    #[test]
    fn checksum_line_matches_the_named_zip() {
        let sums = b"\
# generated
aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  marathon-manager-0.6.10-linux-x64.zip
bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb *marathon-manager-0.6.10-windows-x64.zip
";
        assert_eq!(
            checksum_for(sums, "marathon-manager-0.6.10-linux-x64.zip").as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(
            checksum_for(sums, "marathon-manager-0.6.10-windows-x64.zip").as_deref(),
            Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        );
        assert_eq!(checksum_for(sums, "missing.zip"), None);
    }

    #[test]
    fn extract_keeps_the_package_and_rejects_parent_paths() {
        let dir = tempfile_dir("extract");
        let zip = package_zip(&[("README.md", b"desk"), ("marathon-manager", b"bin")]);
        extract_package(&zip, &dir).unwrap();
        assert_eq!(fs::read(dir.join("README.md")).unwrap(), b"desk");
        assert_eq!(fs::read(dir.join("marathon-manager")).unwrap(), b"bin");

        let bad = raw_zip("marathon-manager/../escape.txt", b"nope");
        let err = extract_package(&bad, &dir.join("bad")).unwrap_err();
        assert!(
            err.to_string().contains("onveilig") || err.to_string().contains("marathon-manager")
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn copy_replaces_the_program_and_keeps_env() {
        let root = tempfile_dir("copy");
        let payload = root.join("payload");
        let install = root.join("install");
        fs::create_dir_all(&payload).unwrap();
        fs::create_dir_all(&install).unwrap();
        fs::write(payload.join("README.md"), b"new").unwrap();
        fs::write(payload.join(binary_name()), b"new-bin").unwrap();
        fs::write(install.join("README.md"), b"old").unwrap();
        fs::write(install.join(binary_name()), b"old-bin").unwrap();
        fs::write(install.join(".env"), b"LOCAL_DATABASE_URL=keep").unwrap();
        copy_payload(&payload, &install).unwrap();
        assert_eq!(fs::read(install.join("README.md")).unwrap(), b"new");
        assert_eq!(fs::read(install.join(binary_name())).unwrap(), b"new-bin");
        assert_eq!(
            fs::read_to_string(install.join(".env")).unwrap(),
            "LOCAL_DATABASE_URL=keep"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn check_and_download_use_the_release_checksum() {
        let zip = package_zip(&[
            ("README.md", b"updated desk"),
            (binary_name(), b"updated-bin"),
        ]);
        let version = bump_patch(current_version());
        let asset = asset_name(&version);
        let sums = format!("{}  {asset}\n", sha256_hex(&zip));
        let server = MockGithub::start(&version, &asset, zip.clone(), sums).await;
        let api = Url::parse(&server.base()).unwrap();
        let update = check_for_update_at(&api)
            .await
            .unwrap()
            .expect("newer release");
        assert_eq!(update.version, version);
        let client = client().unwrap();
        let bytes = download(&client, &update.asset_url, update.asset_size)
            .await
            .unwrap();
        assert_eq!(bytes, zip);
        let sums = download(&client, &update.checksum_url, 1024).await.unwrap();
        assert_eq!(
            checksum_for(&sums, &update.asset_name).unwrap(),
            sha256_hex(&zip)
        );
    }

    fn bump_patch(version: &str) -> String {
        let (major, minor, patch) = parse_version(version).unwrap();
        format!("{major}.{minor}.{}", patch + 1)
    }

    fn tempfile_dir(label: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "marathon-manager-update-test-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn package_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            let options = SimpleFileOptions::default();
            zip.add_directory("marathon-manager/", options).unwrap();
            for (name, bytes) in files {
                zip.start_file(format!("marathon-manager/{name}"), options)
                    .unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    fn raw_zip(name: &str, bytes: &[u8]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    struct MockGithub {
        base: String,
    }

    impl MockGithub {
        async fn start(version: &str, asset: &str, zip: Vec<u8>, sums: String) -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let base = format!("http://127.0.0.1:{port}/");
            let body = format!(
                r#"{{"tag_name":"v{version}","body":"test","assets":[{{"name":"{asset}","url":"{base}asset","size":{}}},{{"name":"SHA256SUMS","url":"{base}sums","size":{}}}]}}"#,
                zip.len(),
                sums.len()
            );
            tokio::spawn(async move {
                loop {
                    let Ok((mut socket, _)) = listener.accept().await else {
                        break;
                    };
                    let mut buf = vec![0; 2048];
                    let n = tokio::io::AsyncReadExt::read(&mut socket, &mut buf)
                        .await
                        .unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..n]);
                    let (content_type, payload) = if request.contains("GET /asset") {
                        ("application/octet-stream", zip.clone())
                    } else if request.contains("GET /sums") {
                        ("text/plain", sums.clone().into_bytes())
                    } else {
                        ("application/json", body.clone().into_bytes())
                    };
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    );
                    let _ =
                        tokio::io::AsyncWriteExt::write_all(&mut socket, header.as_bytes()).await;
                    let _ = tokio::io::AsyncWriteExt::write_all(&mut socket, &payload).await;
                }
            });
            Self { base }
        }

        fn base(&self) -> String {
            self.base.clone()
        }
    }
}
