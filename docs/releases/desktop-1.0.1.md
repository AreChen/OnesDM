## English

- Paste a page address into **New download** and choose **Find media**. OnesDM can find direct media files and HLS or DASH playlists on supported pages without the yt-dlp plugin.
- Pair the desktop app with browser extension 1.6.3. Select a video and its separate M4A or complete WebM audio file to save them together. OnesDM keeps the original streams and tries MP4 first, with MKV as a fallback.
- When a page has no playlist, you can select consecutive TS or fMP4 parts. Include the initialization file for each fMP4 track. Check that you have the beginning and end before merging.
- Some sites only expose playback inside the browser. YouTube downloads that fail verification and UMP-only playback remain unsupported. This release does not record playback or decrypt DRM-protected tracks.

## 中文

- 在「新建下载」里粘贴网页地址，点「解析媒体」。网页提供直链、HLS 或 DASH 播放清单时，无需安装 yt-dlp 插件也能找到并下载媒体。
- 配合浏览器扩展 1.6.3，选中视频和独立的 M4A 或完整 WebM 音频，就能把画面和声音合到一起。合并保留原始音画，优先保存为 MP4，必要时使用 MKV。
- 网页没有播放清单时，可以手动选择编号连续的 TS 或 fMP4 片段。每条 fMP4 轨道还要选中初始化文件，合并前请核对开头和结尾是否齐全。
- 部分网站只提供浏览器内播放。YouTube 下载验证失败和仅提供 UMP 播放流的情况仍未解决。本版不录屏，也不解密受 DRM 保护的轨道。
