//! User-initiated inspection. Fetch the input once. Never execute scripts or
//! download an embedded resource until the user has chosen it.
use std::{collections::HashSet, sync::LazyLock, time::Duration};

use html5ever::tokenizer::{
    BufferQueue, StartTag, Tag, Token, TokenSink, TokenSinkResult, Tokenizer, states::RawKind,
};
use reqwest::{Url, header};
use tokio_util::sync::CancellationToken;

use crate::{DashCatalog, Error, HlsCatalog, HttpOptions, Result, dash, hls, http};

const MAX_BODY: usize = 2 * 1024 * 1024;
const MAX_URL: usize = 16 * 1024;
const MAX_LINKS: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Hls,
    Dash,
    Video,
    Audio,
}

#[derive(Clone)]
pub struct Link {
    pub url: Url,
    pub kind: Kind,
}

pub enum Inspection {
    Hls(HlsCatalog),
    Dash(DashCatalog),
    File(Kind),
    Page(Vec<Link>),
}

fn web(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str().len() <= MAX_URL
}

pub(crate) fn addresses_byte_range(url: &Url) -> bool {
    url.query_pairs().any(|(key, _)| {
        matches!(
            key.to_ascii_lowercase().as_str(),
            "range" | "bytestart" | "byteend" | "bytes" | "byterange"
        )
    })
}

// An initialization segment is a valid MP4 container, but not a movie.
// Preserve these URLs in manifests and explicit merge selections only.
fn is_part(url: &Url) -> bool {
    static INIT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)/(?:init(?:ialization)?(?:[-_.][^/]*)?|[^/]+[-_.]init)\.(?:mp4|m4a|m4s|cmfv|cmfa)$")
            .expect("valid initialization segment pattern")
    });
    addresses_byte_range(url) || INIT.is_match(url.path())
}

pub fn kind(url: &Url, mime: &str) -> Option<Kind> {
    let mime = mime.split(';').next()?.trim().to_ascii_lowercase();
    let ext = url
        .path()
        .rsplit('/')
        .next()?
        .rsplit_once('.')
        .map_or("", |(_, x)| x);
    let ext = ext.to_ascii_lowercase();
    match mime.as_str() {
        "application/vnd.apple.mpegurl"
        | "application/x-mpegurl"
        | "application/mpegurl"
        | "audio/mpegurl"
        | "audio/x-mpegurl"
        | "audio/vnd.apple.mpegurl" => return Some(Kind::Hls),
        "application/dash+xml" => return Some(Kind::Dash),
        "text/html"
        | "application/xhtml+xml"
        | "video/mp2t"
        | "video/iso.segment"
        | "audio/iso.segment" => return None,
        _ => {}
    }
    match ext.as_str() {
        "m3u8" => Some(Kind::Hls),
        "mpd" => Some(Kind::Dash),
        "ts" | "m4s" | "cmfv" | "cmfa" => None,
        _ if mime.starts_with("audio/") => Some(Kind::Audio),
        _ if mime.starts_with("video/") || mime == "application/mp4" => Some(Kind::Video),
        _ if !matches!(
            mime.as_str(),
            "" | "application/octet-stream" | "binary/octet-stream" | "application/ogg"
        ) =>
        {
            None
        }
        "mp4" | "m4v" | "webm" | "mov" | "mkv" | "avi" | "flv" | "ogv" | "mpg" | "mpeg" => {
            Some(Kind::Video)
        }
        "mp3" | "m4a" | "aac" | "opus" | "flac" | "ogg" | "oga" | "wav" | "weba" | "aiff" => {
            Some(Kind::Audio)
        }
        _ => None,
    }
}

struct Sources {
    page: Url,
    base: Option<Url>,
    seen: HashSet<Url>,
    links: Vec<Link>,
    script: Option<String>,
    attempts: usize,
}

fn attr<'a>(tag: &'a Tag, key: &str) -> &'a str {
    tag.attrs
        .iter()
        .find(|a| &*a.name.local == key)
        .map_or("", |a| &a.value)
}

impl Sources {
    fn add(&mut self, raw: &str, mime: &str) {
        let raw = raw.trim();
        if self.links.len() == MAX_LINKS
            || self.attempts >= 512
            || raw.is_empty()
            || raw.len() > MAX_URL
            || raw.starts_with('#')
            || raw.chars().any(char::is_control)
        {
            return;
        }
        self.attempts += 1;
        let Ok(mut url) = self.base.as_ref().unwrap_or(&self.page).join(raw) else {
            return;
        };
        url.set_fragment(None);
        if !web(&url)
            || url == self.page
            || (self.page.scheme() == "https" && url.scheme() != "https")
        {
            return;
        }
        if let Some(kind) = kind(&url, mime)
            && !(matches!(kind, Kind::Audio | Kind::Video) && is_part(&url))
            && self.seen.insert(url.clone())
        {
            self.links.push(Link { url, kind });
        }
    }

    fn literals(&mut self, text: &str) {
        // Only literal media paths in JSON or inline player configuration.
        // Never evaluate a script, generate URLs or inspect browser storage.
        static URLS: LazyLock<regex::Regex> = LazyLock::new(|| {
            regex::Regex::new(r#"(?i)["']([^"'<>\\\x00-\x20]+\.(?:m3u8|mpd|mp4|m4v|webm|mov|mkv|mp3|m4a|ogg|opus|aac|flac|wav)(?:[?#][^"'<>\\\x00-\x20]*)?)["']"#)
                .expect("valid media path pattern")
        });
        if self.links.len() == MAX_LINKS || self.attempts >= 512 {
            return;
        }
        let text = text
            .replace("\\/", "/")
            .replace("\\u002F", "/")
            .replace("\\u002f", "/")
            .replace("\\u0026", "&")
            .replace("\\u003d", "=")
            .replace("\\u003D", "=")
            .replace("&amp;", "&");
        for item in URLS.captures_iter(&text).take(512) {
            self.add(&item[1], "");
            if self.links.len() == MAX_LINKS || self.attempts >= 512 {
                break;
            }
        }
    }
}

impl TokenSink for Sources {
    type Handle = ();

    fn process_token(&mut self, token: Token, _: u64) -> TokenSinkResult<()> {
        match token {
            Token::TagToken(tag) if tag.kind == StartTag => match &*tag.name {
                "base" if self.base.is_none() && !attr(&tag, "href").is_empty() => {
                    self.base = self.page.join(attr(&tag, "href")).ok().filter(web);
                }
                "video" | "audio" | "source" => {
                    for key in ["src", "data-src"] {
                        self.add(attr(&tag, key), attr(&tag, "type"));
                    }
                }
                "meta" => {
                    for key in ["property", "name", "itemprop"] {
                        let field = attr(&tag, key).to_ascii_lowercase();
                        if matches!(
                            field.as_str(),
                            "og:video"
                                | "og:video:url"
                                | "og:video:secure_url"
                                | "og:audio"
                                | "og:audio:url"
                                | "og:audio:secure_url"
                                | "twitter:player:stream"
                                | "contenturl"
                        ) {
                            self.add(attr(&tag, "content"), "");
                        }
                    }
                }
                "link"
                    if matches!(attr(&tag, "as"), "video" | "audio")
                        || attr(&tag, "rel").eq_ignore_ascii_case("alternate") =>
                {
                    self.add(attr(&tag, "href"), attr(&tag, "type"))
                }
                "a" => {
                    let href = attr(&tag, "href");
                    if tag.attrs.iter().any(|a| &*a.name.local == "download")
                        || href.split(['?', '#']).next().is_some_and(|v| {
                            v.to_ascii_lowercase().ends_with(".m3u8")
                                || v.to_ascii_lowercase().ends_with(".mpd")
                        })
                    {
                        self.add(href, attr(&tag, "type"));
                    }
                }
                "script" => {
                    self.script = Some(String::new());
                    return TokenSinkResult::RawData(RawKind::ScriptData);
                }
                "style" | "textarea" | "title" => {
                    return TokenSinkResult::RawData(RawKind::Rawtext);
                }
                _ => {}
            },
            Token::CharacterTokens(chars) if let Some(script) = &mut self.script => {
                script.push_str(&chars)
            }
            Token::TagToken(tag)
                if &*tag.name == "script"
                    && let Some(script) = self.script.take() =>
            {
                self.literals(&script)
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

/// Public, static page references only. The caller must not auto-fetch the list.
pub fn embedded_links(page: &Url, text: &str) -> Vec<Link> {
    if text.len() > MAX_BODY || !web(page) {
        return Vec::new();
    }
    let mut page = page.clone();
    page.set_fragment(None);
    let mut sources = Sources {
        page,
        base: None,
        links: vec![],
        seen: HashSet::new(),
        script: None,
        attempts: 0,
    };
    if text.trim_start().starts_with(['{', '[']) {
        sources.literals(text);
    } else {
        let mut input = BufferQueue::default();
        input.push_back(text.into());
        let mut tokenizer = Tokenizer::new(sources, Default::default());
        let _ = tokenizer.feed(&mut input);
        tokenizer.end();
        sources = tokenizer.sink;
    }
    sources.links.sort_by_key(|link| match link.kind {
        Kind::Hls | Kind::Dash => 0,
        Kind::Video => 1,
        Kind::Audio => 2,
    });
    sources.links
}

pub async fn inspect(
    url: &Url,
    options: &HttpOptions,
    cancel: CancellationToken,
) -> Result<Inspection> {
    if !web(url) {
        return Err(Error::InvalidDownloadAddress);
    }
    let client = http::network_client(
        options.proxy.as_ref(),
        options.proxy_mode,
        options.user_agent.as_deref(),
        options.tun_egress.as_ref(),
    )?;
    let fetch = async {
        let request = client
            .get(url.clone())
            .header(header::ACCEPT_ENCODING, "identity");
        let mut response = http::send_media(&client, request, &cancel).await?;
        if !response.status().is_success() {
            return Err(Error::HttpStatus(response.status().as_u16()));
        }
        let page = response.url().clone();
        let mime = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let hint = kind(&page, &mime);
        if let Some(file @ (Kind::Video | Kind::Audio)) = hint {
            return Ok(Inspection::File(file));
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_BODY as u64)
            || response
                .headers()
                .get(header::CONTENT_ENCODING)
                .is_some_and(|v| v != "identity")
        {
            return Err(Error::InvalidHttpResponse);
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| Error::InvalidHttpResponse)?
        {
            if body.len() + chunk.len() > MAX_BODY {
                return Err(Error::InvalidHttpResponse);
            }
            body.extend_from_slice(&chunk);
        }
        let text = std::str::from_utf8(&body)
            .map_err(|_| Error::InvalidHttpResponse)?
            .trim_start_matches('\u{feff}')
            .trim_start();
        if text.starts_with("#EXTM3U") {
            return hls::catalog_from_bytes(text.as_bytes()).map(Inspection::Hls);
        }
        if matches!(hint, Some(Kind::Dash))
            || text.starts_with("<MPD")
            || (text.starts_with("<?xml") && text.contains("<MPD"))
        {
            return dash::catalog_from_bytes(text.as_bytes(), &page).map(Inspection::Dash);
        }
        if matches!(hint, Some(Kind::Hls)) {
            return Err(Error::Hls);
        }
        Ok(Inspection::Page(embedded_links(&page, text)))
    };
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(Error::Cancelled),
        result = tokio::time::timeout(Duration::from_secs(15), fetch) => result.unwrap_or(Err(Error::InvalidHttpResponse))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, http::StatusCode, routing::get};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn markup_and_configuration_are_parsed_without_running_code() {
        let page = Url::parse("https://example.test/show/1").unwrap();
        let links = embedded_links(
            &page,
            r#"
            <base href="../media/">
            <VIDEO src="movie.MP4#t=1"></VIDEO><source src="movie.MP4">
            <audio data-src="../audio/song.opus"></audio>
            <link rel="alternate" type="application/dash+xml" href="dashEndpoint">
            <meta property="og:video:secure_url" content="https://cdn.test/clip.webm">
            <script>window.data={"src":"https:\/\/cdn.test\/live.m3u8?a=1\u0026b=2"}</script>
            <!-- <video src="hidden.mp4"> -->
            <style>video {background:url('ignore.mp4')}</style>
            <video src="blob:https://example.test/1"></video>
            <a href="javascript:fake.m3u8">ignore</a>
            <source src="http://host.test/downgrade.mp4">
            <source src="https://user@host.test/bad.mp4">
            <source src="segment.m4s" type="video/mp4">
            <source src="file:///tmp/fake.mp4">
        "#,
        );
        assert_eq!(links.len(), 5);
        assert_eq!(links[0].url.path(), "/media/dashEndpoint");
        assert_eq!(links[0].kind, Kind::Dash);
        assert_eq!(links[1].kind, Kind::Hls);
        assert_eq!(links[1].url.query(), Some("a=1&b=2"));
        assert_eq!(links[2].url.path(), "/media/movie.MP4");
        assert_eq!(links[4].url.path(), "/audio/song.opus");
    }

    #[test]
    fn page_does_not_offer_initialization_or_partial_files_as_whole_movies() {
        let page = Url::parse("https://example.test/").unwrap();
        let sources = embedded_links(
            &page,
            r#"
            <video src="/movie.mp4?Range=0-40"></video>
            <source src="/track?byteStart=200" type="audio/mp4">
            <script>let parts = ["init.mp4","preview-init.mp4","initialization_1.m4a","movie.mp4?bytes=1-2"];</script>
            <source src="/original.mp4">
            <video src="/index.m3u8"></video>
        "#,
        );
        assert_eq!(sources.len(), 2);
        assert_eq!(sources[0].url.path(), "/index.m3u8");
        assert_eq!(sources[1].url.path(), "/original.mp4");
    }

    #[test]
    fn discovery_is_bounded_and_ignores_unusable_links() {
        let page = Url::parse("https://example.test/").unwrap();
        let source = (0..100)
            .map(|n| format!("<video src='{n}.mp4'></video>"))
            .collect::<String>();
        assert_eq!(embedded_links(&page, &source).len(), MAX_LINKS);
        assert!(embedded_links(&page, &"x".repeat(MAX_BODY + 1)).is_empty());
        assert!(embedded_links(&page, "<video src='#same'></video>").is_empty());
        let links = embedded_links(
            &page,
            r#"{"contentUrl":"\/song.flac","extra":"\/stream.mpd"}"#,
        );
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].kind, Kind::Dash);
        assert_eq!(links[1].kind, Kind::Audio);
    }

    #[tokio::test]
    async fn one_request_per_probe_no_automatic_following_of_candidates_or_unauthorized_retries() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let router = Router::new()
            .route(
                "/page",
                get(move || {
                    counter.fetch_add(1, Ordering::SeqCst);
                    async { axum::response::Html("<video src='/stream.m3u8'></video>") }
                }),
            )
            .route(
                "/stream.m3u8",
                get({
                    let counter = calls.clone();
                    move || {
                        counter.fetch_add(1, Ordering::SeqCst);
                        async { StatusCode::UNAUTHORIZED }
                    }
                }),
            )
            .route(
                "/file",
                get(|| async { ([(header::CONTENT_TYPE, "audio/ogg")], "sample") }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let page = Url::parse(&format!("http://{addr}/page")).unwrap();
        let options = HttpOptions::default();
        let Inspection::Page(links) = inspect(&page, &options, CancellationToken::new())
            .await
            .unwrap()
        else {
            panic!("page expected")
        };
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let token = CancellationToken::new();
        token.cancel();
        assert!(matches!(
            inspect(&links[0].url, &options, token).await,
            Err(Error::Cancelled)
        ));
        assert!(matches!(
            inspect(&links[0].url, &options, CancellationToken::new()).await,
            Err(Error::HttpStatus(401))
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(matches!(
            inspect(
                &page.join("/file").unwrap(),
                &options,
                CancellationToken::new()
            )
            .await,
            Ok(Inspection::File(Kind::Audio))
        ));
    }
}
