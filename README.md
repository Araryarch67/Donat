# Donat

A media downloader for 20 platforms, written in Rust: TikTok, Instagram, YouTube, X, Spotify, SoundCloud, Pinterest, Apple Music, Facebook, RedNote, Douyin, Bilibili, Threads, Bandcamp, Pixiv, Reddit, TeraBox, Weibo, SharePoint/OneDrive and Scribd.

## What's included

- **`donat-gui`**: the desktop and mobile app (egui, Material 3 style, 9 colour palettes, 11 languages). Pages:
  - **Home**: paste a link and analyze it. Batch mode handles many links at once.
  - **Profiles**: search a username and scroll their posts in a feed laid out like that platform. Download one post or a selection.
  - **Gallery**, **History**, **Tools** and **Settings**.
- **`donat`**: the CLI and an interactive REPL:
  - `donat <url>`
  - `donat profile tiktok khaby.lame -n 20 -d`
  - `donat login instagram`
  - `donat import-cookies tiktok cookies.txt`
- **`donat mcp`**: an MCP server over stdio for AI agents. Tools: `list_platforms`, `inspect_media`, `download_media`, `list_profile`, `download_profile`, `login`, `history`.

  ```json
  { "mcpServers": { "donat": { "command": "C:/path/to/donat.exe", "args": ["mcp"] } } }
  ```

Logins happen in a WebView window. Donat saves the cookies under `~/.donat/cookies/` and sends them only to that platform's own domains. Set `DONAT_HOME` to move the data folder.

### Optional tools

- **ffmpeg** on PATH, or `DONAT_FFMPEG`: needed for HLS streams, the video and audio tools, and video thumbnails in the Gallery.
- **Chrome, Edge or Chromium**, or `DONAT_CHROME`: needed for Scribd export and the sniffer's deep scan.

## Building

```sh
cargo build --release          # target/release/donat(.exe) and donat-gui(.exe)
cargo test
```

| Platform | Notes |
|---|---|
| Windows | Works out of the box. The WebView login uses WebView2, which ships with Windows 10/11. |
| macOS | `cargo build --release`. The WebView login uses WKWebView. |
| Linux | Install the dev packages first: `libwebkit2gtk-4.1-dev libgtk-3-dev libssl-dev libxdo-dev`. |
| Android | Install `rustup target add aarch64-linux-android` and the NDK. Then add `[lib] crate-type = ["cdylib", "rlib"]` and build with `cargo apk build --lib --features android` (or `x build`). The GUI enters through `android_main`, using NativeActivity. |
| iOS | Build the library for `aarch64-apple-ios` on macOS and embed it with an Xcode/winit shell such as `cargo-mobile2`. |

Features that differ on mobile:
- The WebView login, Scribd export and the sniffer's deep scan are desktop-only. On mobile, import cookies from Settings → Platforms instead.
- Clipboard detection and the file pickers are also desktop-only.
- Mobile builds use rustls; desktop builds use the OS TLS.

## Deliberately left out

Donat does not include these features:
- **TikTok finder IP spoofing**: the `X-Forwarded-For` / `Client-IP` headers used to dodge rate limits.
- **Third-party link-bypass APIs**: these use hardcoded keys and forge session tokens. The link resolver still follows redirects, meta refresh, base64 parameters and boost.ink.
- **The OTA JS engine download.**

Donat also has these limits:
- It never solves CAPTCHA or Cloudflare challenges. TikWM sits behind one, so TikTok profiles show only the latest posts.
- SharePoint/OneDrive respects an owner's "block download" setting.
- Scribd saves only what the public embed renders.

## Credits

Donat is a Rust port of [Mori](https://github.com/coflyn/Mori) by coflyn. Like Mori, it is licensed under GPL-3.0 (see `LICENSE`).
