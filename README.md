<div align="center">

<img src="assets/brand/icon-256.png" alt="Donat logo" width="128">

# Donat

A fast, private media downloader for 20 platforms.

[![Latest release](https://img.shields.io/github/v/release/Araryarch67/Donat?style=flat-square&label=release&color=e8e0d0)](https://github.com/Araryarch67/Donat/releases/latest)
[![License: GPL-3.0](https://img.shields.io/github/license/Araryarch67/Donat?style=flat-square&color=e8e0d0)](LICENSE)
[![Built with Rust](https://img.shields.io/badge/built_with-Rust-e8e0d0?style=flat-square)](https://www.rust-lang.org)

[**Download**](https://github.com/Araryarch67/Donat/releases/latest) · [Features](#features) · [Usage](#usage) · [Building](#building)

<img src="assets/screenshots/home.png" alt="Donat home screen" width="860">

</div>

## Overview

Donat saves videos, audio and photos from a link or from a whole profile. It runs on Windows, macOS, Linux, Android and iOS, and also ships as a command-line tool and an MCP server. All processing happens on your device. There is no Donat account or server.

## Features

- **Paste and download.** Detects the platform and lists every available quality. Batch mode takes many links, loads them at a pace you set, and saves them all in the best resolution with one button.
- **Profiles.** Browse a creator's posts in a native-style feed, with inline video playback and swipeable photo posts.
- **Fast transfers.** Large files are fetched over parallel connections, and a Downloads page shows live progress.
- **Gallery and albums.** Everything you save lands in one Gallery, grouped by day and by folder, with pinch to zoom and swipe between photos. Switch between **All**, every photo and video on the device, and **Donat**, only what you saved with Donat. On Android it can be your default gallery app. It comes with full file details: location, size, type, resolution, duration and codecs. Group files into your own albums without moving them.
- **17 built-in tools.** Video frames to HD photos, background removal, chroma key and twibbon frames, plus video, audio, image, PDF and lookup utilities.
- **Private by design.** Sign-in sessions stay on your device and are sent only to the platform they belong to.
- **Automatic updates.** New releases are detected on launch and installed in one click.

<table>
  <tr>
    <td width="40%"><img src="assets/screenshots/tools.png" alt="Tools"></td>
    <td width="40%"><img src="assets/screenshots/profiles.png" alt="Profiles"></td>
    <td width="20%"><img src="assets/screenshots/phone.png" alt="Phone layout"></td>
  </tr>
  <tr>
    <td align="center"><sub>Tools</sub></td>
    <td align="center"><sub>Profiles</sub></td>
    <td align="center"><sub>Phone</sub></td>
  </tr>
</table>

### Supported platforms

| | | | | |
|---|---|---|---|---|
| TikTok | Instagram | YouTube | X (Twitter) | Spotify |
| Apple Music | SoundCloud | Pinterest | Facebook | Threads |
| Bandcamp | Pixiv | Bilibili | Douyin | RedNote |
| Weibo | Reddit | TeraBox | SharePoint / OneDrive | Scribd |

WhatsApp profile photos and statuses are available from **Tools**.

### Tools

**Image**

| Tool | What it does |
|---|---|
| Remove background | Cut out the subject with on-device AI models (MODNet, ISNet, U²-Net). Restore and eraser brushes fix the edges by hand. |
| Remove colour | Chroma key a green screen, white backdrop or any flat colour to transparent. The colour is picked automatically. |
| Twibbon | Place a photo inside a twibbon frame template. The frame's photo area is detected automatically; drag and zoom to fit. |
| Image Converter | Convert between WebP, JPG and PNG, and adjust quality or scale. |

**Video and audio**

| Tool | What it does |
|---|---|
| Video to Photos | Split a video into frames, pick the ones you like, and save them 2× or 4× larger with [Real-ESRGAN](https://github.com/xinntao/Real-ESRGAN), on your device. |
| Video Compressor | Reduce video file size while keeping visual quality. |
| Video to Audio | Extract the soundtrack from any local video file. |
| Video FPS Converter | Change the frame rate to 15, 24, 30, 60 or a custom value. |

**PDF**

| Tool | What it does |
|---|---|
| Compress PDF | Reduce PDF file size while keeping it readable. |
| Images to PDF | Combine several photos or images into one PDF. |
| PDF to Images | Export PDF pages as high-quality JPG or PNG images. |

**Web and lookup**

| Tool | What it does |
|---|---|
| Web Media Sniffer | Find the videos, audio and images on any web page. |
| Link Resolver | Follow Safelinku, Move2Link, `.ink` and other short links to their destination. |
| Username Checker | Check whether a handle is available on 20+ platforms. |
| TikTok User Finder | Look up an account's creation date, HD avatar, numeric ID and public stats. |
| Anime Scene Search | Identify the anime title, episode and scene from a screenshot. |
| WhatsApp | Save contacts' profile photos and statuses. |

Image tools open JPEG, PNG, WebP, GIF, BMP, TIFF, ICO, TGA, QOI and more directly. AVIF, HEIC/HEIF and JPEG XL open through FFmpeg. Results from every tool are saved to the Gallery.

AI models are not bundled with the app. Each model downloads the first time you use it.

## Installation

Download the file for your system from the [latest release](https://github.com/Araryarch67/Donat/releases/latest).

| System | File |
|---|---|
| Windows 10/11 (x64) | `windows-x64.exe` |
| macOS 11+ (Apple Silicon and Intel) | `macos-universal` |
| Linux (x64) | `linux-x64` |
| Android 8+ | `android-arm64.apk` · `android-arm32.apk` · `android-x86_64-chromebook.apk` |
| iOS | `ios-unsigned.ipa` |

Command-line builds are published alongside the app as `donat-cli-*`.

<details>
<summary>Platform notes</summary>

- **macOS:** the build is not notarized. The first time, right-click the app and choose **Open**.
- **Linux:** make the file executable with `chmod +x`. Sign-in windows require WebKitGTK 4.1.
- **Android:** most phones use `arm64`. Use `arm32` for older 32-bit devices and `x86_64-chromebook` for Intel or AMD Chromebooks.
- **iOS:** the `.ipa` is unsigned. Install it with a sideloading tool such as AltStore.

</details>

### Optional dependencies

| Dependency | Required for | Path override |
|---|---|---|
| [FFmpeg](https://ffmpeg.org) | HLS streams, media tools, inline playback, video thumbnails | `DONAT_FFMPEG` |
| Chrome, Edge or Chromium | Scribd export, deep scan in the media sniffer | `DONAT_CHROME` |

## Usage

### Desktop and mobile app

Paste a link on **Home** and select **Analyze**, or search a username on **Profiles**.

### Command line

```sh
donat <url>                                 # download a link
donat profile tiktok <username> -n 20 -d    # download a profile's latest 20 posts
donat login instagram                       # sign in through a browser window
donat import-cookies tiktok cookies.txt     # import an existing session
donat                                       # interactive mode
```

Run `donat --help` for the full reference.

### MCP server

`donat mcp` exposes Donat to AI agents over the [Model Context Protocol](https://modelcontextprotocol.io).

```json
{
  "mcpServers": {
    "donat": { "command": "/path/to/donat", "args": ["mcp"] }
  }
}
```

Available tools: `list_platforms`, `inspect_media`, `download_media`, `list_profile`, `download_profile`, `login`, `history`.

## Building

Requires Rust 1.85 or newer.

```sh
cargo build --release    # target/release/donat and donat-gui
cargo test
```

<details>
<summary>Platform requirements</summary>

| Target | Requirements |
|---|---|
| Windows | None. Sign-in uses WebView2, which ships with Windows 10/11. |
| macOS | Xcode command line tools |
| Linux | `libwebkit2gtk-4.1-dev` `libgtk-3-dev` `libssl-dev` `libxdo-dev` |
| Android | Android NDK and [`cargo-apk`](https://crates.io/crates/cargo-apk). See [`android.yml`](.github/workflows/android.yml). |
| iOS | macOS with Xcode. See [`ios.yml`](.github/workflows/ios.yml). |

</details>

Releases are built by GitHub Actions. Pushing a `v*` tag builds every platform and publishes the release.

## Privacy and responsible use

- Sessions are stored in `~/.donat/cookies/`. Set `DONAT_HOME` to use a different data folder.
- Donat collects no analytics. Its only request to a Donat service is the update check against GitHub Releases.
- Donat does not solve CAPTCHAs, bypass bot protection or spoof IP addresses. It respects SharePoint and OneDrive download restrictions.

Download only content you have the right to save, and respect each platform's terms and each creator's rights.

## Acknowledgements

Inspired by [Mori](https://github.com/coflyn/Mori) by coflyn. The link scrapers in `src/scrapers/` are adapted from Mori's scraper modules.

## License

Licensed under [GPL-3.0-or-later](LICENSE).
