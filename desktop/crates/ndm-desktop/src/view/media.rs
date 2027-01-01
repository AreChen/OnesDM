use super::*;
use gpui_kit::component::Disableable;
use ndm_core::media_probe::{self, Inspection, Kind, Link};

pub(super) struct PageMedia {
    pub source: String,
    links: Vec<Link>,
    selected: Option<usize>,
    denied: bool,
}

impl PageMedia {
    pub fn selected(&self) -> Option<&Link> {
        self.links.get(self.selected?)
    }
}

fn resource_label(link: &Link, index: usize, language: Language) -> String {
    let kind = match link.kind {
        Kind::Hls => "HLS",
        Kind::Dash => "DASH",
        Kind::Video => language.text("视频", "Video"),
        Kind::Audio => language.text("音频", "Audio"),
    };
    let host = link.url.host_str().unwrap_or_default();
    let name = link
        .url
        .path_segments()
        .and_then(|mut p| p.next_back())
        .unwrap_or_default();
    let name: String = percent_encoding::percent_decode_str(name)
        .decode_utf8_lossy()
        .chars()
        .filter(|c| !c.is_control())
        .take(42)
        .collect();
    format!("{} · {kind} · {host}/{name}", index + 1)
}

const MAX_AUDIO_TRACKS: usize = 8;

fn toggle_dash_audio(
    selection: &[usize],
    tracks: &[ndm_core::DashAudio],
    index: usize,
) -> Vec<usize> {
    let mut selected = if selection.is_empty() {
        tracks
            .iter()
            .filter(|track| track.default)
            .map(|track| track.index)
            .collect()
    } else {
        selection.to_vec()
    };
    let Some(track) = tracks.iter().find(|track| track.index == index) else {
        return selected;
    };
    if selected.contains(&index) {
        selected.retain(|item| *item != index);
    } else {
        selected.retain(|item| {
            tracks
                .iter()
                .find(|track| track.index == *item)
                .is_some_and(|other| other.group != track.group)
        });
        if selected.len() < MAX_AUDIO_TRACKS {
            selected.push(index);
        }
    }
    selected
}

impl Desktop {
    pub(super) fn reset_media(&mut self) {
        if let Some((_, cancel)) = self.media_probe.take() {
            cancel.cancel();
        }
        self.page_media = None;
        self.reset_catalogs();
    }

    fn reset_catalogs(&mut self) {
        self.hls_catalog = None;
        self.dash_catalog = None;
        self.hls_variant = None;
        self.hls_audio.clear();
        self.dash_variant = None;
        self.dash_audio.clear();
    }

    pub(super) fn inspect_media(&mut self, cx: &mut Context<Self>) {
        if matches!(self.update_state, UpdateState::Installing) || self.media_probe.is_some() {
            return;
        }
        let source = self.url_input.read(cx).value().trim().to_owned();
        let Some(url) = reqwest::Url::parse(&source)
            .ok()
            .filter(|_| !source.chars().any(char::is_control))
        else {
            self.set_notice(
                self.text("请输入有效的媒体链接。", "Enter a valid media URL.")
                    .into(),
                cx,
            );
            return;
        };
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
        {
            self.set_notice(
                self.text(
                    "媒体链接须使用 HTTP 或 HTTPS。",
                    "Media URLs must use HTTP or HTTPS.",
                )
                .into(),
                cx,
            );
            return;
        }
        self.reset_media();
        self.probe_media(source, url, false, cx);
    }

    fn probe_media(
        &mut self,
        source: String,
        url: reqwest::Url,
        child: bool,
        cx: &mut Context<Self>,
    ) {
        let options = ndm_core::HttpOptions {
            proxy_mode: if self.task_route == ProxyMode::Inherit {
                self.preferences.download_route
            } else {
                self.task_route
            },
            proxy: self.preferences.default_proxy(),
            tun_egress: self.preferences.tun_egress.clone(),
            user_agent: self.preferences.user_agent.clone(),
            ..Default::default()
        };
        let cancel = tokio_util::sync::CancellationToken::new();
        self.media_probe = Some((source.clone(), cancel.clone()));
        self.clear_notice();
        let token = cancel.clone();
        let result = self
            .runtime
            .spawn(async move { media_probe::inspect(&url, &options, token).await });
        cx.spawn(async move |view, cx| {
            let result = result
                .await
                .unwrap_or(Err(ndm_core::Error::InvalidHttpResponse));
            let _ = view.update(cx, |this, cx| {
                if cancel.is_cancelled() {
                    return;
                }
                this.media_probe = None;
                if this.new_download_open && this.url_input.read(cx).value().trim() == source {
                    this.apply_inspection(source, child, result, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply_inspection(
        &mut self,
        source: String,
        child: bool,
        result: ndm_core::Result<Inspection>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(Inspection::Hls(catalog)) => self.hls_catalog = Some((source, catalog)),
            Ok(Inspection::Dash(catalog)) => self.dash_catalog = Some((source, catalog)),
            Ok(Inspection::File(kind)) if !child => {
                if let Ok(url) = reqwest::Url::parse(&source) {
                    self.page_media = Some(PageMedia {
                        source,
                        links: vec![Link { url, kind }],
                        selected: Some(0),
                        denied: false,
                    });
                }
            }
            Ok(Inspection::Page(links)) if !child => {
                self.page_media = Some(PageMedia {
                    source,
                    links,
                    selected: None,
                    denied: false,
                });
            }
            Err(ndm_core::Error::HttpStatus(401 | 403)) => {
                let page = self.page_media.get_or_insert_with(|| PageMedia {
                    source,
                    links: vec![],
                    selected: None,
                    denied: true,
                });
                page.denied = true;
                page.selected = None;
            }
            failure => {
                if let Some(page) = &mut self.page_media {
                    page.selected = None;
                }
                let message = match failure {
                    Err(ndm_core::Error::DashDrmUnsupported) => self.text(
                        "此 DASH 媒体受 DRM 保护，无法下载。", "This DASH media is DRM-protected and cannot be downloaded."),
                    Err(ndm_core::Error::DashDynamicUnsupported) => self.text(
                        "此链接是动态 DASH 直播，目前支持静态 DASH 和 HLS 直播。", "This is a dynamic DASH stream; static DASH and HLS live streams are supported."),
                    _ => self.text("无法读取媒体选项，请检查格式、链接和代理。", "Could not inspect media; check the format, URL and proxy."),
                };
                self.set_notice(message.into(), cx);
            }
        }
    }

    pub(super) fn page_media_panel(
        &self,
        page: &PageMedia,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let source = page.source.clone();
        let mut panel = div()
            .id("media-resources")
            .flex()
            .flex_col()
            .gap_2()
            .max_h(px(148.))
            .overflow_y_scroll()
            .text_xs()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(if page.denied {
                        self.text(
                            "网站拒绝访问。请在原网页查看能否登录或验证。",
                            "Access denied. Check the page for sign-in or verification.",
                        )
                    } else if page.links.is_empty() {
                        self.text(
                            "未找到可直接下载的媒体。播放视频后再查看扩展中的资源。",
                            "No direct media found. Play the video and check the extension.",
                        )
                    } else {
                        self.text("选择要下载的媒体", "Choose media to download")
                    }))
                    .child(
                        Button::new("media-page-open")
                            .small()
                            .label(self.text("打开原网页", "Open page"))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                if let Some(page) = crate::failure::web_page(&source) {
                                    cx.open_url(&page);
                                }
                            })),
                    )
                    .child(
                        Button::new("media-page-dismiss")
                            .small()
                            .disabled(self.media_probe.is_some())
                            .label(self.text("返回原链接", "Use original URL"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reset_media();
                                cx.notify();
                            })),
                    ),
            );
        for (index, link) in page.links.iter().enumerate() {
            let label = resource_label(link, index, self.preferences.language);
            panel = panel.child(
                Button::new(("media-resource", index))
                    .small()
                    .flex_shrink_0()
                    .when(page.selected == Some(index), |button| button.primary())
                    .disabled(self.media_probe.is_some())
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.media_probe.is_some() {
                            return;
                        }
                        let Some(page) = &mut this.page_media else {
                            return;
                        };
                        if page.source != this.url_input.read(cx).value().trim() {
                            return;
                        }
                        let Some(link) = page.links.get(index).cloned() else {
                            return;
                        };
                        let source = page.source.clone();
                        page.selected = Some(index);
                        page.denied = false;
                        this.reset_catalogs();
                        if matches!(link.kind, Kind::Hls | Kind::Dash) {
                            this.probe_media(source, link.url, true, cx);
                        }
                        cx.notify();
                    })),
            );
        }
        panel
    }

    pub(super) fn dash_options_panel(
        &self,
        catalog: &DashCatalog,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tone = crate::motion::ThemeTone::current(cx);
        let selected = self.dash_variant.or_else(|| {
            catalog
                .representations
                .iter()
                .max_by_key(|item| item.bandwidth)
                .map(|item| item.index)
        });
        let mut qualities = div().flex().flex_wrap().gap_2();
        for representation in &catalog.representations {
            let index = representation.index;
            let resolution = representation
                .resolution
                .map(|(w, h)| format!("{w} × {h}"))
                .unwrap_or_else(|| representation.id.clone());
            qualities = qualities.child(
                Button::new(("dash-representation", index))
                    .small()
                    .when(selected == Some(index), |button| button.primary())
                    .label(format!(
                        "{resolution} · {:.1} Mbps",
                        representation.bandwidth as f64 / 1_000_000.
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dash_variant = Some(index);
                        cx.notify();
                    })),
            );
        }
        let mut audio = div().flex().flex_wrap().gap_2().child(
            Button::new("dash-audio-auto")
                .small()
                .when(self.dash_audio.is_empty(), |button| button.primary())
                .label(self.text("自动", "Auto"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dash_audio.clear();
                    cx.notify();
                })),
        );
        let tracks = Arc::new(catalog.audio_tracks.clone());
        let effective_audio: Vec<_> = catalog
            .audio_tracks
            .iter()
            .filter(|track| {
                if self.dash_audio.is_empty() {
                    track.default
                } else {
                    self.dash_audio.contains(&track.index)
                }
            })
            .collect();
        for track in &catalog.audio_tracks {
            let index = track.index;
            let chosen = if self.dash_audio.is_empty() {
                track.default
            } else {
                self.dash_audio.contains(&index)
            };
            let label = track
                .label
                .clone()
                .or_else(|| track.language.clone())
                .unwrap_or_else(|| track.id.clone());
            let tracks = tracks.clone();
            audio = audio.child(
                Button::new(("dash-audio", index))
                    .small()
                    .disabled(
                        effective_audio.len() >= MAX_AUDIO_TRACKS
                            && !effective_audio
                                .iter()
                                .any(|selected| selected.group == track.group),
                    )
                    .when(chosen, |button| button.primary())
                    .label(format!("{label} · {} kbps", track.bandwidth / 1000))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dash_audio = toggle_dash_audio(&this.dash_audio, &tracks, index);
                        cx.notify();
                    })),
            );
        }
        div()
            .id("dash-options")
            .max_h(px(150.))
            .overflow_y_scroll()
            .rounded_lg()
            .border_1()
            .border_color(rgb(tone.rgb(0x28344b, 0xe3e8f2)))
            .bg(rgb(tone.rgb(0x141d2d, 0xffffff)))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.text("DASH 清晰度与音轨", "DASH quality and audio")),
            )
            .child(qualities)
            .child(audio)
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(tone.rgb(0xa0b0cc, 0x6c7b94)))
                    .child(self.text(
                        "音轨最多选 8 个，同一音轨选择一种码率。",
                        "Choose up to 8 tracks, with one bitrate per track.",
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::toggle_dash_audio;
    fn track(index: usize, group: usize, default: bool) -> ndm_core::DashAudio {
        ndm_core::DashAudio {
            index,
            group,
            default,
            id: index.to_string(),
            language: None,
            label: None,
            bandwidth: 128_000,
            codecs: None,
        }
    }

    #[test]
    fn dash_audio_adds_languages_to_the_default_but_replaces_bitrates_in_a_group() {
        let tracks = vec![track(0, 1, true), track(1, 1, false), track(2, 2, false)];
        let selected = toggle_dash_audio(&[], &tracks, 2);
        assert_eq!(selected, vec![0, 2]);
        let selected = toggle_dash_audio(&selected, &tracks, 1);
        assert_eq!(selected, vec![2, 1]);
        assert_eq!(toggle_dash_audio(&selected, &tracks, 2), vec![1]);
        assert_eq!(toggle_dash_audio(&[1], &tracks, 1), Vec::<usize>::new());
    }

    #[test]
    fn dash_audio_limit_keeps_eight_groups_but_allows_a_bitrate_replacement() {
        let mut tracks: Vec<_> = (0..9)
            .map(|index| track(index, index, index == 0))
            .collect();
        tracks.push(track(9, 0, false));
        let selected: Vec<_> = (0..8).collect();
        assert_eq!(toggle_dash_audio(&selected, &tracks, 8), selected);
        let replaced = toggle_dash_audio(&selected, &tracks, 9);
        assert_eq!(replaced.len(), 8);
        assert!(replaced.contains(&9));
        assert!(!replaced.contains(&0));
    }
}
