# Pasteboard for Mac

[English](README_EN.md) | 简体中文

一款原生 macOS 剪贴板历史工具。使用 Rust 与 AppKit 构建，支持自动粘贴、图片预览、置顶、可配置快捷键和本地历史存储，无 WebView 或 Electron。

**系统要求：** macOS 13 或更高版本 · **当前版本：** 1.0.2 · **许可：** MIT

## 下载与安装

[下载 Pasteboard 1.0.2 DMG](https://github.com/Henry1027666/Pasteboard-for-Mac/releases/download/v1.0.2/Pasteboard-1.0.2.dmg)

1. 打开 DMG，将 **Pasteboard.app** 拖入 **Applications**。
2. 启动应用，菜单栏会出现剪切板图标。
3. 按 **⌘⇧V** 打开历史。首次自动粘贴前，请在 macOS 的辅助功能设置中允许 Pasteboard。

当前安装包使用 ad-hoc 本地签名，未进行 Apple Developer ID 签名与公证。

## 界面预览

以下截图使用独立生成的示例数据，不包含真实剪贴板内容。

### 历史列表

<p align="center">
  <img src="docs/screenshots/history.png" alt="Pasteboard 历史列表" width="450">
</p>

### 高清图片详情

详情与历史组成同一个面板。图片预览按当前显示尺寸异步生成，不会简单放大列表缩略图。

<p align="center">
  <img src="docs/screenshots/detail.png" alt="Pasteboard 高清图片详情" width="850">
</p>

### 设置

<p align="center">
  <img src="docs/screenshots/settings.png" alt="Pasteboard 设置" width="430">
</p>

## 功能

- **选择后自动粘贴**：点击条目或按 `Enter` 即可粘贴；`⌥Enter` 仅复制。
- **可配置全局快捷键**：默认 `⌘⇧V`，可在设置中重新录制。
- **统一详情面板**：历史与详情无缝展开，整体保持居中，并带平滑动画。
- **多种内容类型**：文本、链接、富文本、图片和文件 URL。
- **高清图片预览**：ImageIO 从原始文件按需降采样，关闭详情即释放。
- **本地历史**：最多 50 条记录，支持去重、置顶、复制次数和时间信息。
- **菜单栏操作**：左键切换历史，右键打开菜单；可暂停记录或忽略下一次复制。
- **原生界面**：使用系统菜单材质，遵循减少动态效果和降低透明度设置。

## 快捷键

| 操作 | 快捷键 |
| --- | --- |
| 打开 / 关闭历史 | `⌘⇧V` |
| 循环选择 | 按住修饰键重复调用全局快捷键，释放后选中 |
| 移动选择 | `↑` / `↓`，或 `⌃P` / `⌃N` |
| 粘贴所选内容 | `Enter` 或 `⌘1`–`⌘9` |
| 仅复制所选内容 | `⌥Enter` 或 `⌥1`–`⌥9` |
| 无格式粘贴 | `⌥⇧Enter` 或 `⌥⇧1`–`⌥⇧9` |
| 使用置顶条目快捷键 | `⌘` / `⌥` + 对应字母 |
| 置顶 / 取消置顶 | `⌥P` |
| 删除当前条目 | `⌥⌫` |
| 显示 / 隐藏详情 | `⌃Space` |
| 清空未置顶历史 | `⌥⌘⌫` |
| 清空全部历史 | `⇧⌥⌘⌫` |
| 设置 | `⌘,` |
| 关闭弹窗 | `Esc` 或点击外部 |

选择历史后默认自动粘贴，`⌘` 同样执行粘贴，`⌥` 用于复制。“默认粘贴为纯文本”会参与上述修饰键行为。

菜单栏图标支持以下操作：

- **左键**：打开或关闭历史。
- **右键**：清空历史、修改快捷键、设置、关于或退出。
- **⌥ + 点击**：暂停或恢复记录。
- **⌥⇧ + 点击**：只忽略下一次复制。

## 数据与隐私

- 历史保存在 `~/Library/Application Support/Pasteboard/`。
- 原始内容使用 BLAKE3 内容寻址，清单采用原子写入。
- 单条捕获上限为 **64MiB**，历史总容量目标上限为 **512MiB**。
- 内存只保留历史摘要、元数据、可见缩略图和当前详情预览；大文本按需读取。
- 排除系统临时、隐藏和常见密码管理器标记的内容。
- 运行时不依赖网络服务。

macOS 没有可靠的通用剪贴板变更通知，因此应用每 500ms 轻量检查一次 `changeCount`，并在应用激活和系统唤醒时立即检查。快捷键、窗口事件、悬停和存储回调均为事件驱动。

## 从源码构建

要求：

- macOS 13 或更高版本
- Rust 1.88 或更高版本
- Xcode 命令行工具

```bash
git clone https://github.com/Henry1027666/Pasteboard-for-Mac.git
cd Pasteboard-for-Mac
cargo test
cargo clippy --all-targets -- -D warnings
./scripts/build-app.sh release
open target/Pasteboard.app
```

构建脚本会生成经过 ad-hoc 签名的 `target/Pasteboard.app`。

### 构建 DMG

```bash
./scripts/build-dmg.sh
```

输出文件为 `target/Pasteboard-1.0.2.dmg`，包含应用和 Applications 快捷方式。

### 调试

```bash
target/Pasteboard.app/Contents/MacOS/Pasteboard --show --stay-visible
```

重新生成应用图标：

```bash
./scripts/make-icon.sh
./scripts/build-app.sh release
```

## 技术实现

- **Rust**：剪贴板捕获、历史管理、快捷键、存储和生命周期管理。
- **AppKit**：菜单栏、列表、设置、详情面板和原生动画。
- **ImageIO**：列表缩略图与按需高清预览。
- **Carbon**：全局快捷键注册。
- **BLAKE3**：内容寻址与去重。

列表只创建可见行并复用行视图。存储、哈希和预览生成由串行工作队列处理，不需要后台异步运行时。

## 验证

- 17 项单元测试，覆盖历史限制、去重、置顶、持久化、缓存清理、快捷键、修饰键动作、预览尺寸和窗口定位。
- `cargo test` 通过。
- `cargo clippy --all-targets -- -D warnings` 通过。
- Release 构建与真实自动粘贴流程已验证。

## 许可

MIT，详见 [LICENSE](LICENSE)。
