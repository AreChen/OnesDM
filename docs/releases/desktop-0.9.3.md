## English

- Downloads of growing log attachments, including 1Panel logs, accept the current response length when the attachment changes between requests. Explicit size and checksum requirements continue to be checked.
- Browser downloads persist the progress-window request when takeover is committed, including when OnesDM starts in the background. On Windows, a progress window briefly appears above normal windows if Windows denies foreground activation.
- Browser Extension 1.6.1 checks the latest download metadata before applying takeover rules, addressing missed CSV downloads whose initial metadata was incomplete. Immediate takeover accepts the current server response size.
- BitTorrent plugin 0.1.3 adds selectable client identities and a custom User-Agent. Update the plugin in the plugin market and choose qBittorrent 5.1.0 for CGPeers torrents.

Upgrade from OnesDM or install the package for your platform from this release. Update the companion browser extension to 1.6.1 using the ZIP included here or the corresponding browser store update. Unpacked extensions can be updated by replacing their files and reloading the extension.

## 中文

- 修复持续增长的日志附件偶发下载失败的问题，包括 1Panel 日志。附件在两次请求之间变化时，采用当前响应长度；明确指定的文件大小和校验要求继续生效。
- 浏览器接管确认时同步持久化进度窗口请求，覆盖 OnesDM 后台启动的情况。Windows 拒绝前台激活时，进度窗口会短暂显示在普通窗口上方。
- 浏览器扩展 1.6.1 在执行接管规则前读取最新下载信息，修复 CSV 等文件初始信息不完整时可能遗漏接管的问题。立即接管时采用服务器当前响应大小。
- BitTorrent 插件 0.1.3 新增客户端标识列表和自定义 User-Agent。请在插件市场更新插件，CGPeers 种子选择 qBittorrent 5.1.0。

可在 OnesDM 内升级，或从本次发布下载对应平台安装包。请使用本次附带的扩展 ZIP 或对应浏览器商店更新，将浏览器扩展升级至 1.6.1。手动加载的扩展可替换文件后重新加载。
