use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use ndm_core::plugins::PluginRegistry;
use ndm_core::{DashOptions, HlsOptions, NewTask, Store, TaskId, TaskOptions, TaskState};
use reqwest::Url;
use serde::Deserialize;
use serde_json::{Value, json};

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub mod appearance;
pub mod characters;
pub mod harness;
pub mod web;

pub const BROWSER_HOST_NAME: &str = "com.onesdm.host";
// Identity of the obsolete manifest, used only to migrate extension authorization.
pub const LEGACY_BROWSER_HOST_NAME: &str = "com.ndmnext.host";

/// Chromium accepts at most 1 MiB from a native host; apply the same limit both ways.
pub const MAX_MESSAGE_BYTES: usize = 1024 * 1024;

/// Build the manifest from the actual installed path, never a wildcard origin.
pub fn native_manifest(name: &str, executable: &Path, ids: &[String]) -> io::Result<Value> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid native host configuration",
        )
    };
    if name.is_empty()
        || name.len() > 255
        || name.split('.').any(|part| {
            part.is_empty()
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
        || ids.is_empty()
        || ids.len() > 16
        || ids
            .iter()
            .any(|id| id.len() != 32 || !id.bytes().all(|b| (b'a'..=b'p').contains(&b)))
        || !executable.is_absolute()
    {
        return Err(invalid());
    }
    let path = executable.to_str().ok_or_else(invalid)?;
    Ok(json!({
        "name": name,
        "description": "OnesDM browser integration",
        "path": path,
        "type": "stdio",
        "allowed_origins": ids.iter().map(|id| format!("chrome-extension://{id}/")).collect::<Vec<_>>(),
    }))
}

pub fn read_frame(reader: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0_u8; 4];
    loop {
        match reader.read(&mut length[..1]) {
            Ok(0) => return Ok(None),
            Ok(_) => break,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    reader.read_exact(&mut length[1..])?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "message too large",
        ));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Some(body))
}

pub fn write_frame(writer: &mut impl Write, message: &[u8]) -> io::Result<()> {
    if message.len() > MAX_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "message too large",
        ));
    }
    writer.write_all(&(message.len() as u32).to_le_bytes())?;
    writer.write_all(message)?;
    writer.flush()
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Status,
    BrowserContext { page_url: Option<String> },
    Prepare { id: TaskId, task: BrowserTask },
    Commit { id: TaskId },
    Abort { id: TaskId },
    Discard { id: TaskId },
    Inspect { id: TaskId },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BrowserTask {
    url: String,
    browser_tracks: Option<Box<ndm_core::BrowserTracks>>,
    source_url: Option<String>,
    suggested_filename: Option<String>,
    expected_size: Option<u64>,
    #[serde(default)]
    media_type: Option<String>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    cookies: Vec<ndm_core::BrowserCookie>,
    plugin: Option<String>,
}

fn browser_cookie_domain(page: &Url, cookie: &ndm_core::BrowserCookie) -> bool {
    let Some(host) = page.host_str() else {
        return false;
    };
    let domain = cookie.domain.trim_start_matches('.');
    if domain.is_empty()
        || cookie.domain.starts_with("..")
        || domain.len() > 253
        || !domain
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        || domain.contains("..")
        || domain.starts_with('-')
        || domain.ends_with(['.', '-'])
    {
        return false;
    }
    let host = host.to_ascii_lowercase();
    let domain = domain.to_ascii_lowercase();
    if !domain.contains('.') && domain != host {
        return false;
    }
    let same_site = host == domain || host.ends_with(&format!(".{domain}"));
    let youtube = host == "youtube.com" || host.ends_with(".youtube.com") || host == "youtu.be";
    same_site || youtube && (domain == "youtube.com" || domain == "google.com")
}

fn valid_browser_cookies(page: &Url, cookies: &[ndm_core::BrowserCookie]) -> bool {
    if cookies.len() > 512 {
        return false;
    }
    let mut bytes = 0_usize;
    for cookie in cookies {
        bytes += cookie.name.len() + cookie.value.len() + cookie.domain.len() + cookie.path.len();
        if bytes > 262_144
            || cookie.name.is_empty()
            || cookie.name.len() > 256
            || !cookie
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
            || cookie.value.len() > 8192
            || cookie.value.chars().any(char::is_control)
            || cookie.path.len() > 1024
            || !cookie.path.starts_with('/')
            || cookie.path.chars().any(char::is_control)
            || !browser_cookie_domain(page, cookie)
        {
            return false;
        }
    }
    true
}

fn web_url(value: &str) -> Option<Url> {
    if value.len() > 65_536 {
        return None;
    }
    let url = Url::parse(value).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}

impl BrowserTask {
    fn validate(self, destination: PathBuf) -> Option<(NewTask, TaskOptions)> {
        let url = web_url(&self.url)?;
        if self
            .source_url
            .as_ref()
            .is_some_and(|source| web_url(source).is_none())
            || self
                .suggested_filename
                .as_ref()
                .is_some_and(|name| name.len() > 1024 || name.chars().any(char::is_control))
            || self
                .media_type
                .as_ref()
                .is_some_and(|mime| mime.len() > 256 || mime.chars().any(char::is_control))
        {
            return None;
        }
        let mut headers = BTreeMap::new();
        let mut bytes = 0_usize;
        for (name, value) in self.headers {
            let name = name.to_ascii_lowercase();
            bytes = bytes.checked_add(name.len() + value.len())?;
            if !matches!(
                name.as_str(),
                "accept"
                    | "accept-language"
                    | "authorization"
                    | "cookie"
                    | "origin"
                    | "referer"
                    | "user-agent"
            ) || bytes > 65_536
                || reqwest::header::HeaderValue::from_str(&value).is_err()
                || headers.insert(name, value).is_some()
            {
                return None;
            }
        }
        let mime = self
            .media_type
            .as_deref()
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let path = url.path().to_ascii_lowercase();
        let generic = matches!(
            mime.as_str(),
            "" | "application/octet-stream" | "binary/octet-stream"
        );
        let is_hls = matches!(
            mime.as_str(),
            "application/vnd.apple.mpegurl"
                | "application/x-mpegurl"
                | "application/mpegurl"
                | "audio/vnd.apple.mpegurl"
                | "audio/mpegurl"
                | "audio/x-mpegurl"
        ) || generic && path.ends_with(".m3u8");
        let is_dash = mime == "application/dash+xml" || generic && path.ends_with(".mpd");
        let options = if let Some(selection) = self.browser_tracks {
            if !headers.is_empty()
                || self.media_type.is_some()
                || self.plugin.is_some()
                || self.expected_size.is_some()
                || self.source_url.is_none()
            {
                return None;
            }
            selection.validate(&url).ok()?;
            TaskOptions::Dash(DashOptions {
                browser_tracks: Some(selection),
                ..Default::default()
            })
        } else if is_hls {
            TaskOptions::Hls(HlsOptions::default())
        } else if is_dash {
            TaskOptions::Dash(DashOptions::default())
        } else if mime.starts_with("video/")
            || mime.starts_with("audio/")
            || mime.starts_with("image/")
            || matches!(mime.as_str(), "application/ogg" | "application/mp4")
            || generic
                && self.plugin.is_none()
                && (media_filename(&path)
                    || self
                        .suggested_filename
                        .as_deref()
                        .is_some_and(media_filename))
        {
            // The browser has already resolved a file. A page engine matching
            // the host must not extract it again or inherit its request headers.
            TaskOptions::AutoHttp
        } else {
            TaskOptions::Auto
        };
        let suggested_filename = self
            .suggested_filename
            .filter(|name| {
                // Chromium sometimes guesses the API route before the attachment headers arrive.
                is_hls
                    || is_dash
                    || ndm_core::http_filename_hint(&url).is_none()
                    || !matches!(name.to_ascii_lowercase().as_str(), "repo" | "download")
                    || url
                        .path_segments()
                        .and_then(|mut segments| segments.next_back())
                        != Some(name.as_str())
            })
            .map(|name| ndm_core::browser_filename(&url, name));
        Some((
            NewTask {
                url: self.url,
                destination,
                suggested_filename,
                source_url: self.source_url,
                expected_size: if is_hls || is_dash {
                    None
                } else {
                    self.expected_size
                },
                headers,
            },
            options,
        ))
    }
}

fn media_filename(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        matches!(
            extension.to_ascii_lowercase().as_str(),
            "mp4"
                | "m4v"
                | "m4s"
                | "ts"
                | "cmfv"
                | "cmfa"
                | "webm"
                | "mkv"
                | "mov"
                | "avi"
                | "flv"
                | "ogv"
                | "mpeg"
                | "mpg"
                | "mp3"
                | "m4a"
                | "aac"
                | "ogg"
                | "oga"
                | "opus"
                | "flac"
                | "wav"
                | "aiff"
                | "aif"
                | "png"
                | "jpg"
                | "jpeg"
                | "webp"
                | "gif"
                | "avif"
                | "svg"
                | "bmp"
                | "ico"
                | "tif"
                | "tiff"
                | "heic"
                | "heif"
        )
    })
}

pub struct Host {
    store: Arc<Store>,
    destination: PathBuf,
}

fn state_name(state: TaskState) -> &'static str {
    match state {
        TaskState::Prepared => "prepared",
        TaskState::Queued => "queued",
        TaskState::Running => "running",
        TaskState::Paused => "paused",
        TaskState::Completed => "completed",
        TaskState::Failed => "failed",
    }
}

impl Host {
    pub fn new(store: Arc<Store>, destination: PathBuf) -> Self {
        Self { store, destination }
    }

    /// Replies intentionally contain no URL, cookies, or diagnostic text from input.
    pub fn handle(&self, message: Value) -> Value {
        let Ok(command) = serde_json::from_value::<Command>(message) else {
            return json!({"ok":false,"error":"invalid_request"});
        };
        match command {
            Command::Status => json!({"ok":true,"protocol":1}),
            Command::BrowserContext { page_url } => {
                let page = page_url.as_deref().and_then(web_url);
                let registry = PluginRegistry::new(self.store.profile_directory());
                let plugins: Vec<_> = registry
                    .list()
                    .unwrap_or_default()
                    .into_iter()
                    .take(128)
                    .map(|plugin| {
                        let eligible = page
                            .as_ref()
                            .is_some_and(|url| plugin.matches_browser_page(url));
                        json!({
                            "id": plugin.manifest.id,
                            "name": plugin.manifest.name,
                            "version": plugin.manifest.version,
                            "page": eligible,
                        })
                    })
                    .collect();
                json!({"ok":true,"protocol":1,"desktop_version":env!("CARGO_PKG_VERSION"),"plugins":plugins,"media_merge":true})
            }
            Command::Prepare { id, task } => {
                // A retry of an existing handoff keeps its original destination even
                // when the application default changes between prepare requests.
                let (destination, original_options) = match self.store.get(id) {
                    Ok(Some(existing)) => (existing.request.destination, Some(existing.options)),
                    Ok(None) => (self.destination.clone(), None),
                    Err(_) => return json!({"ok":false,"error":"prepare_failed"}),
                };
                let requested_plugin = task.plugin.clone();
                let browser_cookies = task.cookies.clone();
                let Some((task, mut options)) = task.validate(destination) else {
                    return json!({"ok":false,"error":"invalid_request"});
                };
                if let Some(plugin) = requested_plugin.as_deref() {
                    if options != TaskOptions::Auto {
                        return json!({"ok":false,"error":"invalid_request"});
                    }
                    let selected = match original_options {
                        Some(TaskOptions::Plugin(original)) if original.id == plugin => {
                            Some(TaskOptions::Plugin(original))
                        }
                        None => self.browser_page_options(&task.url, plugin),
                        _ => None,
                    };
                    let Some(mut selected) = selected else {
                        return json!({"ok":false,"error":"plugin_unavailable"});
                    };
                    let Some(page) = web_url(&task.url) else {
                        return json!({"ok":false,"error":"invalid_request"});
                    };
                    if !valid_browser_cookies(&page, &browser_cookies)
                        || (!browser_cookies.is_empty() && task.headers.contains_key("cookie"))
                    {
                        return json!({"ok":false,"error":"invalid_request"});
                    }
                    if let TaskOptions::Plugin(ref mut options) = selected
                        && !browser_cookies.is_empty()
                    {
                        options.browser_cookies = browser_cookies;
                    }
                    options = selected;
                } else if !browser_cookies.is_empty() {
                    return json!({"ok":false,"error":"invalid_request"});
                } else if let Some(TaskOptions::Plugin(original)) = &original_options
                    && options == TaskOptions::Auto
                {
                    options = TaskOptions::Plugin(original.clone());
                } else if original_options.is_none()
                    && options == TaskOptions::Auto
                    && let Ok(url) = Url::parse(&task.url)
                    && let Ok(Some(plugin)) = PluginRegistry::new(self.store.profile_directory())
                        .task_options(&url, None, Default::default())
                {
                    options = plugin;
                }
                match self.store.prepare_with_options(id, &task, &options) {
                    Ok(task) => json!({"ok":true,"state":state_name(task.state)}),
                    Err(_) => json!({"ok":false,"error":"prepare_failed"}),
                }
            }
            Command::Commit { id } => match self.store.commit_with_progress_window(id) {
                Ok(task) => json!({"ok":true,"state":state_name(task.state)}),
                Err(_) => json!({"ok":false,"error":"commit_failed"}),
            },
            Command::Abort { id } => match self.store.abort(id) {
                Ok(()) => json!({"ok":true}),
                Err(_) => json!({"ok":false,"error":"abort_failed"}),
            },
            Command::Discard { id } => match self.store.request_discard(id) {
                Ok(state) => json!({"ok":true,"state":state.map(state_name).unwrap_or("missing")}),
                Err(_) => json!({"ok":false,"error":"discard_failed"}),
            },
            Command::Inspect { id } => match self.store.get(id) {
                Ok(Some(task)) => {
                    let output_size = task
                        .output_path
                        .as_ref()
                        .and_then(|path| std::fs::symlink_metadata(path).ok())
                        .filter(|metadata| metadata.file_type().is_file())
                        .map(|metadata| metadata.len());
                    json!({"ok":true,"state":state_name(task.state),"size_verified":task.size_verified,"output_size":output_size})
                }
                Ok(None) => json!({"ok":true,"state":"missing"}),
                Err(_) => json!({"ok":false,"error":"inspect_failed"}),
            },
        }
    }

    fn browser_page_options(&self, page: &str, id: &str) -> Option<TaskOptions> {
        let source = web_url(page)?;
        let registry = PluginRegistry::new(self.store.profile_directory());
        let plugin = registry.get(id).ok().flatten()?;
        if !plugin.matches_browser_page(&source) {
            return None;
        }
        registry
            .task_options(&source, Some(id), Default::default())
            .ok()
            .flatten()
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "browser_unix.rs"]
pub mod browser;
#[cfg(target_os = "macos")]
pub use browser as macos;
