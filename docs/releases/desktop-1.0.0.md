## English

- When adding a download, click **Choose folder** next to **Save to** to pick a destination in your system file browser. You can still type a path. Canceling keeps your text and the default folder stays the same.
- Browser downloads can go straight to a running OnesDM instance. The task list reuses unchanged records, and the speed display only checks active transfers.
- HTTP downloads can keep the first bytes returned by the server. Small files can finish in one request, and parallel downloads can start making progress sooner.
- When a site redirects a download to a CDN, verified ranges can reuse that address during the transfer. If it expires, OnesDM can ask the original site for a fresh address.
- OnesDM can start assembling a file on the destination drive while later parts are still downloading. The progress window tells you when all the bytes have arrived and only local work remains.
- For large HTTP downloads, smaller parts can reach the drive earlier. Windows writes them to disk more often, reducing the wait after the transfer.
- If one of the last few parts of a parallel HTTP download stops receiving data, OnesDM can retry the missing bytes sooner. Slow transfers that keep receiving data continue without interruption.
- On Windows, the folder button selects the saved file in Explorer. It recognizes the Downloads shortcut even if you moved the folder to another drive. If the folder is only open in a background tab, OnesDM opens a separate window and leaves the other tabs alone.
- When a website puts a long string of plus signs right before the file extension, OnesDM treats it as a space. Names like `C++.zip` keep their plus signs.
- If a server cannot resume a transfer and drops the connection before the first 8 MiB, OnesDM tries once more from the beginning. It checks any known length and SHA-256 before saving.
- Updated the desktop app and browser host to Rust 1.101.0 and refreshed the download, media and database libraries.

## 中文

- 新建下载时，点「保存至」右边的「选择文件夹」，就能在系统窗口里选目录。也可以继续手输路径。点取消会保留原来的输入，默认下载目录不变。
- 浏览器可以把下载直接交给已运行的 OnesDM。刷新列表时会复用没变的历史记录，更新速度时只查看正在传输的任务。
- 下载 HTTP 文件时，首次请求收到的数据可以直接用上。小文件有机会一次请求就下完，分段下载也能更早看到进度。
- 网站把下载转到另一台服务器时，可校验的分段能直接沿用这次跳转得到的地址。临时地址过期后，OnesDM 可以回到原网站获取新地址。
- 后面的分段还在下载时，前面已收齐的分段就能先写进目标盘。网络下载结束后，进度窗口会提示正在本地合并。
- 下载大文件时，OnesDM 会根据服务器响应速度调整分段大小。Windows 会更早分批写入硬盘，减少下载结束后等待保存的时间。
- HTTP 并行下载只剩最后几段时，如果某一段迟迟收不到数据，OnesDM 会提前重试，只补缺少的部分。速度慢但仍在持续接收数据的连接会继续下载。
- 在 Windows 上点文件夹按钮，可以在资源管理器里选中下载好的文件。「下载」目录移到其他盘也能识别。如果目录只在后台标签页打开，OnesDM 会另开一个窗口，保留原来的标签页。
- 网站在扩展名前放了一长串加号时，OnesDM 会把它们整理成一个空格。`C++.zip` 这样的文件名会保留加号。
- 如果服务器不支持续传，且下载不到 8 MiB 就断线，OnesDM 会从头再试一次。已知的文件大小和 SHA-256 仍会在保存前核对。
- 桌面端和浏览器宿主升级到 Rust 1.101.0，并更新了下载、媒体和数据库相关依赖。
