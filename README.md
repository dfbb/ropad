# Ropad

[![License: MITNC-1.1](https://img.shields.io/badge/License-MITNC--1.1-red.svg)](https://github.com/the-shop/mitnc/blob/v1.1/LICENSE)

A native macOS infinite text-card notepad written in Rust and AppKit. Press `⌘V` anywhere in the feed to permanently capture text snippets as Markdown cards, search across hundreds of thousands of lines without lag, and keep every edit backed up locally in SQLite.

<p align="center">
  <img src="assets/ropad-preview.png" alt="Ropad macOS interface preview (1:1)" width="540" />
</p>

> Preview rendered 1:1 from [`assets/ropad-preview.html`](assets/ropad-preview.html) using Ropad's actual Catppuccin Mocha palette, embedded JetBrains Mono font, and 16×16 JRPG pixel-art sprites.

## Purpose & Key Features

Ropad is built for developers, writers, and researchers who constantly paste commands, notes, prompts, and text snippets and want a fast, permanent, zero-cloud scratchpad that stays out of the way.

- **Instant Paste-to-Card Feed**: Press `⌘V` to append pasted text as a timestamped card at the bottom of your chronological notebook, or click **New Card** (`新建卡片`) to draft a blank card directly in edit mode.
- **Virtualized High-Volume Scrolling**: Fenwick-tree layout indexing, LRU preview/render caching, and on-demand AppKit cell recycling keep scrolling smooth even across tens of thousands of cards.
- **Dynamic 10-Line Collapse & Inline Markdown Editing**: Cards collapse to 10 visual wrapped lines (reflowing dynamically on window resize). Click a collapsed card to expand, click again to edit raw Markdown, and press `⌘S` to commit a version or `Esc` to collapse.
- **Frequent Card Promotion**: Copy counts are tracked per card; clicking copy displays a status toast with copy count and character count, and cards copied more than twice (`copy_count > 2`) automatically stay pinned below the newest chronological card ordered by copy count.
- **Full-Text Search**: Instant SQLite FTS5 search (`⌘F`) with CJK short-query fallback and live match highlighting across both Normal Mode and Recycle Bin.
- **Immutable Version History & Recycle Bin**: Every edit creates an immutable version you can inspect and restore; deleting a card performs a soft delete (`is_deleted = 1`) into the **Recycle Bin** (`回收箱`) with one-click restoration.
- **Local-First Persistence & Automatic Backups**:
  - Live database: `~/.ropad/ropad.sqlite`
  - Automatic lossless compressed SQL snapshot every 10 newly added cards: `~/Documents/ropad.sql.gz`
- **Themes, Typography & Pixel-Art Chrome**:
  - 10 curated WCAG-checked themes (`Catppuccin Mocha`, `Catppuccin Latte`, `TokyoNight`, `TokyoNight Day`, `Dracula`, `Gruvbox Dark`, `Nord`, `Rose Pine`, `Solarized Dark`, `Solarized Light`)
  - Embedded `JetBrains Mono` default font plus local macOS font selection and font size controls (`⌘,`)
  - Custom 16×16 full-color JRPG pixel-art UI icons and a titlebarless macOS window with saved frame restoration and nearest-screen clamping

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `⌘V` | Paste clipboard text as a new card |
| `⌘F` | Focus the search field |
| `⌘S` | Commit the active edit as a new version |
| `Esc` | Collapse active card, or exit Recycle Bin |
| `⌘,` | Open Preferences (theme, font size, font family) |
| `⌘Q` | Save state and quit Ropad |

## Installation

### Requirements

- **macOS 13.0 (Ventura) or later** (Apple Silicon or Intel)
- **Rust toolchain** (Edition 2024; install via [rustup.rs](https://rustup.rs))
- Xcode Command Line Tools (`xcode-select --install`) for `iconutil` and `codesign`

### Option 1: Build and Install `Ropad.app` (Recommended)

Clone the repository and run the macOS packaging script:

```bash
git clone https://github.com/dfbb/ropad.git
cd ropad
./scripts/package-macos.sh
```

This builds the release binary, generates `Ropad.icns`, signs the bundle (ad-hoc by default, or using `ROPAD_CODESIGN_IDENTITY`), and writes both `dist/macos/Ropad.app` and `dist/macos/Ropad-macos-<arch>.zip`.

Copy the app into `/Applications` and launch it:

```bash
cp -R dist/macos/Ropad.app /Applications/
open /Applications/Ropad.app
```

### Option 2: Run Directly with Cargo

```bash
git clone https://github.com/dfbb/ropad.git
cd ropad
cargo run --release
```

## Running Tests

```bash
# Headless core unit tests (SQLite, FTS5, backup roundtrip, Fenwick virtualization, Feed state machine)
cargo test --lib

# Native AppKit UI & responder-chain integration tests (macOS only)
cargo test --test macos_ui
```

## License

MIT + No Capture License (MITNC-1.1). See [LICENSE](LICENSE).
