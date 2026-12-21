<div align="center">

# Donat

**Save media from 20 platforms. One app for desktop and mobile, plus a CLI and an MCP server.**

[![Release](https://img.shields.io/github/v/release/Araryarch67/Donat?label=release)](https://github.com/Araryarch67/Donat/releases/latest)
[![License](https://img.shields.io/github/license/Araryarch67/Donat)](LICENSE)
![Rust](https://img.shields.io/badge/rust-2024-orange)
![Platforms](https://img.shields.io/badge/platforms-windows%20%7C%20macos%20%7C%20linux%20%7C%20android%20%7C%20ios-lightgrey)

[Download](#download) · [Features](#features) · [CLI](#command-line) · [MCP server](#mcp-server) · [Building](#building-from-source)

</div>

---

Donat is a media downloader written in Rust. Paste a link and pick the quality you want. You can also open a creator's profile and save their posts, and edit the results with the built-in tools. Everything runs on your own device: there is no Donat server and no account to create.

**Supported platforms:** TikTok · Instagram · YouTube · X · Spotify · Apple Music · SoundCloud · Pinterest · Facebook · Threads · RedNote · Douyin · Bilibili · Bandcamp · Pixiv · Reddit · Weibo · TeraBox · SharePoint/OneDrive · Scribd · plus WhatsApp statuses and profile photos.

## Download

Get the latest build from the [Releases page](https://github.com/Araryarch67/Donat/releases/latest).

| System | File | Notes |
|---|---|---|
| Windows 10/11 | `Donat-…-windows-x64.exe` | Single executable, no installer. |
| macOS 11+ | `Donat-…-macos-universal` | Apple Silicon and Intel. Unsigned: the first time, right-click the file and choose **Open**. |
| Linux x64 | `Donat-…-linux-x64` | Run `chmod +x` on it first. Needs WebKitGTK 4.1 for sign-in windows. |
| Android 8+ | `Donat-…-android-arm64.apk` | Most phones. |
| | `Donat-…-android-arm32.apk` | Older 32-bit phones. |
| | `Donat-…-android-x86_64-chromebook.apk` | Intel and AMD Chromebooks. ARM Chromebooks use the arm64 APK. |
| iOS | `Donat-…-ios-unsigned.ipa` | Unsigned. Install it with a sideloading tool such as AltStore. |

The command-line tool is published next to the app as `donat-cli-…` for Windows, macOS and Linux.

Donat checks for new releases when it starts. On desktop, **Updates** downloads the new version, installs it and restarts the app. On Android it opens the new APK for the system installer.

## Features

### Downloading
- **Paste and analyze.** Donat detects the platform and lists every available video, audio track and photo. You choose the quality. Batch mode handles many links at once.
- **Carousels and slideshows.** Preview each photo in a full-screen viewer and save all of them or only the ones you pick.
- **Fast transfers.** Large files are fetched over several connections at once. Streams are converted in parallel.
- **Downloads page.** Shows live progress, speed and time left. You can cancel, retry or open each item.

### Profiles
- Search a username and scroll their posts in a feed laid out like the platform itself.
- Videos play inline, with sound, seeking and looping. Photo posts can be swiped.
- Download a single post or a selection.

### Library
- **Gallery** collects everything you have saved and edited, and **History** keeps a record of past downloads.

### Tools
| | |
|---|---|
| **Image** | Background removal (MODNet and rembg models, run on your device), colour keying (chroma key), automatic twibbon frames with restore and eraser brushes |
| **Video and audio** | Compressor, audio extractor, frame-rate changer, format converter |
| **PDF** | PDF to images, images to PDF |
| **Links** | Media sniffer for any web page, short-link resolver |
| **Lookup** | Username search, TikTok user search, anime source search |
| **WhatsApp** | Profile photos, and statuses from the Android `.Statuses` folder |

AI models are **not bundled**. Each one downloads the first time you use it.

### Interface
- Minimal design with 9 colour palettes, light and dark themes, 11 languages and the Space Grotesk typeface.
- Separate layouts for phones, tablets and desktops. On Windows and Linux, Donat draws its own title bar.
- Only one window runs at a time. Opening Donat again brings the existing window forward.

## Command line

```sh
donat <url>                              # analyze and download a link
donat profile tiktok <username> -n 20 -d # download a profile's latest 20 posts
donat login instagram                    # sign in through a browser window
donat import-cookies tiktok cookies.txt  # or import an existing session
donat                                    # interactive mode
```

Run `donat --help` for every command and option.

## MCP server

`donat mcp` runs a [Model Context Protocol](https://modelcontextprotocol.io) server over stdio. AI agents can use it to inspect and download media.

```json
{ "mcpServers": { "donat": { "command": "/path/to/donat", "args": ["mcp"] } } }
```

Tools: `list_platforms`, `inspect_media`, `download_media`, `list_profile`, `download_profile`, `login`, `history`.

## Privacy

- Sign-in happens in a real browser window. Cookies are stored locally in `~/.donat/cookies/` and sent only to that platform's own domains.
- Set `DONAT_HOME` to keep all of Donat's data in another folder.
- Donat collects no analytics. Its only own network request is the update check against the GitHub Releases API.

## Optional dependencies

| Tool | Used for | Override |
|---|---|---|
| [ffmpeg](https://ffmpeg.org) | HLS streams, video and audio tools, inline playback, video thumbnails | `DONAT_FFMPEG` |
| Chrome, Edge or Chromium | Scribd export, the sniffer's deep scan | `DONAT_CHROME` |

## Building from source

You need Rust 1.85 or newer (2024 edition).

```sh
cargo build --release   # target/release/donat and donat-gui
cargo test
```

| Target | Requirements |
|---|---|
| Windows | None. Sign-in uses WebView2, which ships with Windows 10/11. |
| macOS | Xcode command line tools. |
| Linux | `libwebkit2gtk-4.1-dev libgtk-3-dev libssl-dev libxdo-dev` |
| Android | Android NDK and [`cargo-apk`](https://crates.io/crates/cargo-apk). See [`.github/workflows/android.yml`](.github/workflows/android.yml) for the exact steps. |
| iOS | macOS with Xcode. See [`.github/workflows/ios.yml`](.github/workflows/ios.yml). |

Releases are built by GitHub Actions. Each platform has its own workflow, and pushing a `v*` tag publishes a release.

Some features are desktop-only: browser sign-in windows, Scribd export, the sniffer's deep scan, clipboard detection and file pickers. On mobile, import cookies from **Settings → Platforms & logins** instead.

## Responsible use

Download only content you have the right to save, and respect each platform's terms and each creator's rights. Donat has some deliberate limits:
- It does not solve CAPTCHAs or bypass bot protection.
- It does not spoof IP addresses.
- It honours SharePoint/OneDrive "block download" settings.
- It saves only the publicly rendered pages of Scribd documents.

## Acknowledgements

Donat was inspired by [Mori](https://github.com/coflyn/Mori) by coflyn. The app, profile feeds, tools, CLI and MCP server were written for Donat. The link scrapers in `src/scrapers/` and the HTTP helper are adapted from Mori's scraper modules.

## License

[GPL-3.0-or-later](LICENSE).
