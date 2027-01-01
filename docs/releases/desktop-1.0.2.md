## English

- Browser extension 1.6.4 can pass site-scoped cookies and the browser User-Agent to a page download explicitly started with Media Downloader. OnesDM encrypts this task data and gives it only to the selected plugin. Update the desktop app, extension, and Media Downloader plugin together for this path.
- Media Downloader 0.2.5 uses a temporary cookie jar so yt-dlp keeps each cookie on its original domain. For YouTube pages, the extension can also pass Google account-domain cookies. After signing in or completing a site check, send the page again from the extension to refresh the task credentials.
- Plugin errors now distinguish an authentication challenge from an unavailable format, invalid source, or local media-processing failure.

## 中文

- 浏览器扩展 1.6.4 在你明确点击「用流媒体下载插件解析本页」后，会把对应网站的 Cookie 和浏览器 User-Agent 交给这条任务。OnesDM 加密保存任务信息，只交给选中的插件。请同时更新桌面端、扩展和流媒体下载插件。
- 流媒体下载插件 0.2.5 用临时 Cookie 文件供 yt-dlp 读取，保留各 Cookie 原本的域名范围。YouTube 页面也可传递 Google 账号域名的 Cookie。登录或完成网站验证后，请从扩展重新发送本页，以更新任务的登录信息。
- 插件错误现在会区分登录验证、没有可用格式、来源无效和本地媒体处理失败。
