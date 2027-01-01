# Companion extension / 配套扩展

## English

1. Install and start the desktop version shown in the ZIP filename.
2. Extract `OnesDM-Extension-Desktop-<desktop-version>-v<extension-version>.zip` into a permanent folder.
3. Open `chrome://extensions` (or `edge://extensions`), turn on Developer mode, choose **Load unpacked**, and select that folder containing `manifest.json`.
4. Open the extension settings and choose **OnesDM** as the download manager. Eligible downloads are now captured; files smaller than 1 MB stay in the browser by default.

On macOS, allow the requested download-folder access when the first download is saved. Saving can wait for that system prompt to be answered.

On Linux, start the app from its extracted directory once to register the native host. See the [Linux installation guide](../desktop/packaging/linux/README.md#browser-extension).

Starting with desktop 0.1.9 / extension 1.1.4, release extensions have the fixed ID `cpapmfpgmpbpnjgibdgkfkdeblamiodm`. The native host authorizes this ID on Windows, macOS, and Linux. The public `key` in the manifest preserves this ID across installation paths; it is not a secret or a signing credential. Store extensions retain their own IDs.

If upgrading an older unpacked extension without a fixed ID, remove the older copy and load the new folder. Check your extension preferences afterward; browser settings from the old ID do not migrate automatically. Keep just one active copy to avoid duplicate takeover. Future ZIP upgrades can replace files in the same folder, followed by **Reload** on the extensions page and a refresh of open webpages.

To keep an older unpacked extension on macOS or Linux, copy its ID from the extensions page into **OnesDM → Settings → Browser extension → Repair connection**. On macOS, the equivalent command is:

```sh
"/Applications/OnesDM.app/Contents/MacOS/ndm-host" --register-browser-hosts <extension-id>
```

On Windows, the bundled helper allows a custom developer ID:

```powershell
pwsh -File .\enable-dev-extension.ps1 -ExtensionId <extension-id>
```

The desktop updater updates the desktop app. Unpacked extensions must be updated manually from the matching release ZIP. OnesDM 0.9.0 uses the `com.onesdm.host` native messaging registration. Update the desktop and companion extension together if your extension still uses the legacy host. Setup carries forward valid extension IDs.

GitHub Actions tests and packages changes to the extension on the main branch.
Use **Run workflow** to build a ZIP on demand and download the
`ndm-next-extension` artifact from the completed run. Desktop releases
include the extension ZIP built from the release tag. An `extension-v*` tag
publishes the extension ZIP and checksum as a separate GitHub Release.
[Browser extension build](https://github.com/AreChen/NDM-Next/actions/workflows/extension-build.yml)

Use **Open page resources** to search and select the images, video, audio,
HLS and DASH resources observed in a tab. The window shows available image
and player previews. The takeover size setting applies to automatic browser
downloads. Under **Settings**, choose one of the nine OnesDM interface
languages or follow the browser. **Versions and plugins** lists the extension, desktop
and installed plugin versions whenever the desktop provides them.

You can also paste a web page URL under **New download** and choose **Find media**. The desktop reads the page without running scripts. Select a listed file, HLS playlist or DASH manifest, then choose **Add download**. Use **Use original URL** to return to the page and its plugin choices. The built-in route works without yt-dlp.

Open **Page resources** to check the files and playlists a player declares, even before playback. For dynamically loaded media, start playback and refresh the resource list. You can also use **Save in browser** in the extension popup for a direct file.

- If an HLS or DASH playlist appears, choose **Download & merge**. OnesDM follows the playlist and saves a single file. Playback can stop once the task is queued.
- Select the MP4 video and its separate M4A or complete WebM audio file, then choose **Merge selected**. Update the desktop app and extension together for this command.
- For numbered TS or fMP4 segments, choose **Merge detected parts** or select a consecutive range. Include the initialization file for each fMP4 track. Without a playlist, the extension only knows about the parts the browser requested. Check the count before saving. A missed beginning or ending cannot be inferred.
- **Save in browser** starts a normal browser download for an individual media file. It does not send browser credentials to the page plugin. A site can allow playback without offering a downloadable file. The manual merge command needs accessible media URLs and does not copy sign-in headers between parts.

OnesDM copies the original streams without recording playback or re-encoding. The local merger tries MP4 first and can use MKV if necessary. DRM-protected tracks are unsupported.

If a page plugin reports **Verification required**, choose **Open page** in the progress window. Complete any steps the site shows, then send the page again to refresh its browser cookies. A site may provide no separate verification page. When you explicitly send a page to the installed Media Downloader (yt-dlp), the extension includes cookies scoped to that site and the browser User-Agent in the task. YouTube pages can also include Google account-domain cookies. OnesDM stores the task encrypted for pause and retry; the extension does not create a separate persistent cookie cache. The plugin uses a temporary domain-scoped cookie file and removes it after the transfer. A site may still reject the plugin request.

The extension offers **Send page to a plugin** when the desktop reports
a compatible installed engine. This sends the page URL to the selected
engine after you click. The compact player control appears on hover or
keyboard focus. Close it for the current page with **×**, or switch off
**Buttons beside media** in the extension settings.

## 简体中文

1. 安装并启动 ZIP 文件名标明的桌面版本。
2. 将 `OnesDM-Extension-Desktop-<桌面版本>-v<扩展版本>.zip` 解压到固定目录。
3. 打开 `chrome://extensions`（Edge 为 `edge://extensions`），开启开发者模式，点击**加载已解压的扩展程序**，选择包含 `manifest.json` 的目录。
4. 打开扩展设置，将下载管理器设为 **OnesDM**。符合规则的下载将自动接管；默认小于 1 MB 的文件仍由浏览器下载。

macOS 首次保存下载时，请允许系统请求的下载目录访问权限。未处理系统提示时，保存过程会等待授权。

Linux 用户从解压目录启动桌面应用一次，即可注册原生宿主。参见 [Linux 安装指南](../desktop/packaging/linux/README.md#browser-extension)。

从桌面版 0.1.9 / 扩展 1.1.4 开始，Release 扩展使用固定 ID `cpapmfpgmpbpnjgibdgkfkdeblamiodm`。Windows、macOS 和 Linux 的原生宿主均预先授权此 ID。manifest 中的公钥 `key` 用于保持不同安装目录下的 ID 一致，不是私钥或签名凭据。商店版继续使用各自的商店 ID。

首次从旧版未固定 ID 的扩展升级，请移除旧副本，再加载新版目录。旧 ID 的扩展设置不会自动迁移，请检查新版设置；只保留一个启用的副本，避免重复接管。以后的 ZIP 更新可以覆盖原目录文件，然后在扩展管理页点击**重新加载**并刷新已打开的网页。

macOS 或 Linux 若要继续使用旧扩展，可复制扩展 ID，粘贴到 **OnesDM → 设置 → 浏览器扩展 → 修复连接**。Windows 自定义开发者 ID 可使用 ZIP 内的 `enable-dev-extension.ps1`。

桌面自动更新只更新桌面程序。解压加载的扩展需手动下载对应 Release ZIP 更新。OnesDM 0.9.0 使用 `com.onesdm.host`。仍使用旧宿主的扩展需与桌面端一起更新，安装时会继承有效的扩展授权。

主分支的扩展改动会触发 GitHub Actions 测试和打包，也可以点 **Run workflow** 手动构建。
构建完成后，在对应运行中下载 `ndm-next-extension` 产物。桌面发布附有同一标签构建的扩展 ZIP。
`extension-v*` 标签会单独发布扩展 ZIP 和校验值。[扩展构建](https://github.com/AreChen/NDM-Next/actions/workflows/extension-build.yml)

不装 yt-dlp 也能解析网页。在桌面端 **新建下载** 中粘贴网址，点 **解析媒体**，选中网页列出的文件、HLS 或 DASH 清单，再点 **添加下载**。点 **返回原链接** 可以重新选择网页解析插件。桌面端不会执行网页脚本。

点 **打开网页资源** 可搜索和选择当前标签页已发现的图片、音视频、HLS 和 DASH。扩展也会查看播放器预先列出的地址。动态加载的媒体可以播放后再刷新列表。单个文件还可从扩展弹窗直接点 **用浏览器保存**。
有可用的图片、播放器封面或视频帧时，资源条目会显示缩略图。文件大小门槛用于自动接管。
在 **设置** 可从 OnesDM 的九种界面语言中选择，或跟随浏览器。**版本与插件** 会显示扩展、
桌面端和已安装插件的版本。

网页把视频拆成很多段时，先播放视频，点 **打开网页资源**。

- 看到 HLS 或 DASH 播放清单时，优先点 **下载并合并**。OnesDM 会按清单取齐分段，合成一个文件。任务加入队列后可以停止播放。
- 画面和声音分开时，勾选 MP4 视频和对应的 M4A 或完整 WebM 音频文件，点 **合并所选**。这项功能需要同时更新扩展和桌面端。
- 只有带编号的 TS 或 fMP4 片段时，可以点 **合并已检测片段**，也可以勾选一段连续的编号。每条 fMP4 轨道还要选中对应的初始化文件。没有清单时，扩展只知道浏览器请求过的片段，请核对数量，开头或结尾可能不完整。
- 单个媒体文件可以点 **用浏览器保存**，由浏览器发起下载，登录信息不会交给网页解析插件。有的网站允许播放但没有提供可下载的文件。手动合并要求各片段的链接能直接访问，不会把登录请求头复制给其他片段。

合并时保留原始画面和声音，不录屏、不转码。本地合并优先保存为 MP4，必要时使用 MKV。不支持受 DRM 保护的轨道。

如果进度窗口显示 **需要验证**，点 **打开原网页** 查看网站提示，完成后再次从扩展发送本页，以获取最新 Cookie。网站可能没有提供单独的验证页。明确点击“用流媒体下载插件解析本页”时，扩展会把对应网站的 Cookie 和浏览器 User-Agent 附在这条任务上；YouTube 页面也可附带 Google 账号域名的 Cookie。桌面端加密保存任务信息以便暂停和重试，扩展不会另建长期 Cookie 缓存。插件使用临时、按域名限定的 Cookie 文件，任务结束后删除。网站仍可能拒绝插件请求。

桌面端发现适用于当前网页的已安装引擎时，扩展会提供用该插件解析本页的入口。
点击后才会把网页链接交给所选插件。播放器旁的小胶囊在鼠标悬停或键盘聚焦时显示。
点 **×** 可在本页隐藏，也可以在扩展设置中关闭 **网页媒体按钮**。
