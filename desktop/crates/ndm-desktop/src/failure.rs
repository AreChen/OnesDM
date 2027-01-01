use crate::preferences::Language;
use ndm_core::{DownloadFailure, Task, TaskOptions, TaskState};

/// Open only the user-provided web page, never a URL from plugin output.
pub(crate) fn authentication_page(task: &Task) -> Option<String> {
    if task.state != TaskState::Failed
        || !matches!(task.options, TaskOptions::Plugin(_))
        || DownloadFailure::from_stored_reason(task.error.as_deref()?)
            != DownloadFailure::PluginAuthentication
    {
        return None;
    }
    web_page(&task.request.url)
}

pub(crate) fn web_page(value: &str) -> Option<String> {
    let url = reqwest::Url::parse(value).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && !value.chars().any(char::is_control))
    .then(|| url.to_string())
}

pub(crate) fn description(code: &str, language: Language) -> &str {
    match code {
        "download SHA-256 does not match the source" => language.text(
            "文件的 SHA-256 与来源提供的摘要不一致，校验失败。",
            "download SHA-256 does not match the source",
        ),
        "dash_drm_unsupported" => language.text(
            "此 DASH 媒体受 DRM 保护，无法下载。",
            "DRM-protected DASH media cannot be downloaded.",
        ),
        "dash_dynamic_unsupported" => language.text(
            "暂不支持动态 DASH 直播，可下载静态 DASH 和 HLS 直播。",
            "Dynamic DASH is unsupported; static DASH and HLS live streams are supported.",
        ),
        "dash_layout_unsupported" => language.text(
            "暂不支持此 DASH 清单或媒体格式。",
            "This DASH manifest or media format is unsupported.",
        ),
        "dash_recovery_conflict" => language.text(
            "媒体与已保存内容不一致，请更换有效下载链接后重新下载。",
            "Saved media no longer matches; replace the download URL to start again.",
        ),
        "media_tool_unavailable" => language.text(
            "本地媒体工具缺失，请重新安装程序。",
            "Local media tools are missing; reinstall the application.",
        ),
        "dash_failed" => language.text(
            "DASH 下载或封装失败，请检查链接与媒体格式。",
            "DASH download or remux failed; check the URL and media format.",
        ),
        "plugin_postprocessing_failed" => language.text(
            "下载插件未能完成媒体合并或封装。",
            "The download plugin could not merge or finalize the media.",
        ),
        "plugin_options_invalid" => language.text(
            "插件选项无效，请检查插件设置。",
            "The plugin options are invalid. Check the plugin settings.",
        ),
        "download plugin network error" => language.text(
            "下载插件网络连接失败，请检查网络或代理设置。",
            "download plugin network error",
        ),
        "download plugin storage error" => language.text(
            "下载插件无法保存文件，请检查磁盘空间和目录权限。",
            "download plugin storage error",
        ),
        "download plugin authentication failed" => language.text(
            "网站要求登录或验证。请打开原网页完成验证，再从扩展重新发送本页。",
            "Sign-in or verification required. Open the original page, complete the check, then send it again from the extension.",
        ),
        "plugin_unsupported_format" => language.text(
            "插件未找到可下载的格式。请检查可选画质和文件格式。",
            "No downloadable format found. Check the available quality and file formats.",
        ),
        "download plugin does not support this source" => language.text(
            "下载插件不支持此链接或文件。",
            "download plugin does not support this source",
        ),
        "download plugin failed" => language.text("下载插件执行失败。", "download plugin failed"),
        _ => code,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_failed_plugin_login_can_offer_the_original_page() {
        let original = "https://example.test/watch?v=123";
        let mut task = Task {
            cache_directory: None,
            policy: Default::default(),
            id: ndm_core::TaskId::new_v4(),
            request: ndm_core::NewTask {
                url: original.into(),
                destination: ".".into(),
                suggested_filename: None,
                source_url: Some("https://other.test/".into()),
                expected_size: None,
                headers: Default::default(),
            },
            options: TaskOptions::Plugin(ndm_core::PluginOptions {
                id: "page".into(),
                values: Default::default(),
                selection: None,
                browser_cookies: Vec::new(),
            }),
            state: TaskState::Failed,
            engine_title: None,
            output_path: None,
            error: Some(DownloadFailure::Network.message().into()),
            size_verified: None,
            progress: None,
        };
        assert!(authentication_page(&task).is_none());
        task.error = Some(DownloadFailure::PluginAuthentication.message().into());
        assert_eq!(authentication_page(&task).as_deref(), Some(original));
        task.state = TaskState::Running;
        assert!(authentication_page(&task).is_none());
        task.state = TaskState::Failed;
        task.options = TaskOptions::AutoHttp;
        assert!(authentication_page(&task).is_none());
    }

    #[test]
    fn verification_only_opens_normal_web_pages() {
        assert_eq!(
            web_page("https://example.test/watch?v=123").as_deref(),
            Some("https://example.test/watch?v=123")
        );
        for bad in [
            "javascript:void(0)",
            "file:///tmp/example",
            "magnet:?xt=1",
            "https://user@host/path",
            "https://host/\npath",
        ] {
            assert!(web_page(bad).is_none());
        }
    }
}
