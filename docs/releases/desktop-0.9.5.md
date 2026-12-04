## English

- Large downloads from `hf-mirror.com` can use multiple connections when the mirror provides a whole-file SHA-256. OnesDM checks the complete file before saving it, even when the download addresses change between segments.

## 中文

- 修复 `hf-mirror.com` 大文件误退回单连接的问题。镜像提供整文件 SHA-256 时，OnesDM 可并行下载各分段，并在保存前校验合并后的文件。
