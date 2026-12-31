# Pasteboard for Mac

English | [简体中文](README.md)

Pasteboard for Mac is a native macOS clipboard manager built with Rust and AppKit. It features automatic paste, customizable global shortcuts, high-resolution image previews, pinned history, and local-only storage in a lightweight menu bar app without Electron or WebView.

**Requirements:** macOS 13 or later · **Current version:** 1.0.0 · **License:** MIT

## Download and Installation

[Download Pasteboard 1.0.0 DMG](https://github.com/Henry1027666/Pasteboard-for-Mac/releases/download/v1.0.0/Pasteboard-1.0.0.dmg)

1. Open the DMG and drag **Pasteboard.app** to **Applications**.
2. Launch the app. A clipboard icon will appear in the menu bar.
3. Press **⌘⇧V** to open your history. Before using automatic paste for the first time, allow Pasteboard in macOS Accessibility settings.

The current package uses an ad-hoc local signature and is not signed with an Apple Developer ID or notarized.

## Screenshots

All screenshots use independently generated sample data and contain no real clipboard contents.

### Clipboard History

<p align="center">
  <img src="docs/screenshots/history.png" alt="Pasteboard clipboard history" width="450">
</p>

### High-Resolution Image Preview

The history and detail views form a single panel. Image previews are generated asynchronously at the current display size instead of simply enlarging list thumbnails.

<p align="center">
  <img src="docs/screenshots/detail.png" alt="Pasteboard high-resolution image preview" width="850">
</p>

### Settings

<p align="center">
  <img src="docs/screenshots/settings.png" alt="Pasteboard settings" width="430">
</p>

## Features

- **Automatic paste on selection**: Click an item or press `Enter` to paste it. Use `⌥Enter` to copy without pasting.
- **Customizable global shortcut**: Open your history with `⌘⇧V` by default and record a new shortcut in Settings.
- **Unified detail panel**: Expand the history and detail views as one centered panel with a seamless animation.
- **Multiple content types**: Text, links, rich text, images, and file URLs.
- **High-resolution image previews**: ImageIO downsamples original files on demand and releases previews when the detail view closes.
- **Local history**: Keep up to 50 entries with deduplication, pinning, copy counts, and timestamps.
- **Menu bar controls**: Left-click to toggle history and right-click for actions. Pause recording or ignore the next copy when needed.
- **Native interface**: Uses the system menu material and respects Reduce Motion and Reduce Transparency settings.

## Keyboard Shortcuts

| Action | Shortcut |
| --- | --- |
| Open or close history | `⌘⇧V` |
| Cycle through items | Hold the modifiers and repeat the global shortcut, then release to select |
| Move selection | `↑` / `↓`, or `⌃P` / `⌃N` |
| Paste selected item | `Enter` or `⌘1`–`⌘9` |
| Copy without pasting | `⌥Enter` or `⌥1`–`⌥9` |
| Paste as plain text | `⌥⇧Enter` or `⌥⇧1`–`⌥⇧9` |
| Use a pinned item shortcut | `⌘` / `⌥` + its assigned letter |
| Pin or unpin an item | `⌥P` |
| Delete selected item | `⌥⌫` |
| Show or hide details | `⌃Space` |
| Clear unpinned history | `⌥⌘⌫` |
| Clear all history | `⇧⌥⌘⌫` |
| Open Settings | `⌘,` |
| Close the popup | `Esc` or click outside |

Selecting an item pastes it by default. `⌘` also pastes, while `⌥` copies without pasting. The “Paste as plain text by default” option is incorporated into these modifier behaviors.

Menu bar icon actions:

- **Left-click**: Open or close history.
- **Right-click**: Clear history, change the shortcut, open Settings or About, or quit.
- **⌥ + click**: Pause or resume recording.
- **⌥⇧ + click**: Ignore only the next copy.

## Data and Privacy

- History is stored in `~/Library/Application Support/Pasteboard/`.
- Original content uses BLAKE3 content addressing, and the manifest is written atomically.
- A single capture is limited to **64MiB**, with a target total history limit of **512MiB**.
- Memory contains history summaries, metadata, visible thumbnails, and the current detail preview. Large text is read on demand.
- Content marked as transient, concealed, or originating from common password managers is excluded.
- The app does not depend on a network service at runtime.

macOS does not provide a reliable general clipboard change notification. Pasteboard therefore performs a lightweight `changeCount` check every 500ms and checks immediately when the app becomes active or the system wakes. Shortcuts, window events, hover handling, and storage callbacks are event-driven.

## Build from Source

Requirements:

- macOS 13 or later
- Rust 1.88 or later
- Xcode Command Line Tools

```bash
git clone https://github.com/Henry1027666/Pasteboard-for-Mac.git
cd Pasteboard-for-Mac
cargo test
cargo clippy --all-targets -- -D warnings
./scripts/build-app.sh release
open target/Pasteboard.app
```

The build script creates an ad-hoc signed app at `target/Pasteboard.app`.

### Build the DMG

```bash
./scripts/build-dmg.sh
```

The output is `target/Pasteboard-1.0.0.dmg`, containing the app and an Applications shortcut.

### Debugging

```bash
target/Pasteboard.app/Contents/MacOS/Pasteboard --show --stay-visible
```

Regenerate the app icon:

```bash
./scripts/make-icon.sh
./scripts/build-app.sh release
```

## Technical Overview

- **Rust**: Clipboard capture, history management, shortcuts, storage, and lifecycle management.
- **AppKit**: Menu bar integration, lists, settings, detail panels, and native animations.
- **ImageIO**: List thumbnails and on-demand high-resolution previews.
- **Carbon**: Global shortcut registration.
- **BLAKE3**: Content addressing and deduplication.

The list creates only visible rows and reuses row views. Storage, hashing, and preview generation run on a serial worker queue without requiring a background async runtime.

## Verification

- 17 unit tests covering history limits, deduplication, pinning, persistence, cache cleanup, shortcuts, modifier actions, preview dimensions, and window positioning.
- `cargo test` passes.
- `cargo clippy --all-targets -- -D warnings` passes.
- Release builds and the real automatic paste workflow have been verified.

## License

MIT. See [LICENSE](LICENSE).
