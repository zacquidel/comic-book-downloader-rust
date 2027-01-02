# Comic Book Downloader (Rust)

A Rust rebuild of [`moistfella/comic-book-downloader`](https://github.com/moistfella/comic-book-downloader) with **both a terminal CLI and a native desktop GUI** (`eframe`/`egui`) for searching, downloading, and automatically renaming comics from GetComics.org.

## Features

- **Desktop GUI (`comic-book-downloader-gui`):**
  - **Search Comic** tab with pagination (`Prev` / `Next`), parsed issue/year badges, and one-click download.
  - **Search Series** tab with automatic year-grouped series runs, `Scan Deeper` pagination, and issue range downloads.
  - **Library** tab listing `.cbz`/`.cbr` archives in your active download folder with one-click single or bulk renaming.
  - **Settings** tab for download folder picker, `ignore_packs`, `auto_rename`, and `check_updates` (auto-saved to `config.json`).
  - Live progress bar (MB transferred, MB/s, ETA), cancel support, and color-coded activity log.
- **Terminal CLI (`comic-book-downloader`):**
  - Interactive single-issue search (`1`), bulk series downloads with background lookahead resolver (`2`), and settings menu (`0`).
  - **Flicker Custom Source mode (`comic-book-downloader flicker`):** Exposes GetComics over Flicker's `CONNECTORS.md` HTTP JSON API (`GET /hello`, `POST /search`, `GET /files/<id>`) so Flicker can search and fetch comics directly into Robin.
- **Smart Link Resolution:** Checks direct HTTP redirects/headers first (rewriting `pixeldrain.com/u/<id>` to the direct API URL) and falls back to driving a local Chromium-based browser (Chrome, Edge, Brave, Chromium, or cached Playwright Chromium) headlessly over the Chrome DevTools Protocol (CDP) — no Python or Playwright install required.
- **Duplicate Detection:** Indexes existing `.cbz` and `.cbr` files and skips issues already downloaded.

## Requirements

- Rust toolchain (`cargo`, edition 2024)
- Active internet connection
- Optional (for JS redirect fallback only): Google Chrome, Microsoft Edge, Brave, or Chromium installed locally

## Download

Grab the latest prebuilt Windows (`.zip`) or Linux (`.tar.gz`) binaries — containing both the GUI and CLI — from the [GitHub Releases](https://github.com/zacquidel/comic-book-downloader-rust/releases/latest) page.

## Build from Source

```bash
# Build both CLI and GUI release binaries
cargo build --release

# Run the GUI
./target/release/comic-book-downloader-gui   # Windows: .\target\release\comic-book-downloader-gui.exe

# Run the CLI
./target/release/comic-book-downloader       # Windows: .\target\release\comic-book-downloader.exe
```

## Flicker Connector

You can run the downloader as a Flicker custom source (`Your own source` in Flicker's **Connections**):

```bash
# Start on loopback (default 127.0.0.1:8741) with an optional Bearer key
./target/release/comic-book-downloader flicker --bind 127.0.0.1:8741 --key your-secret-key
```

In Flicker, add **Your own source** pointing to `http://127.0.0.1:8741` (and the same key if set). The connector implements:

- `GET /hello` — returns `{"name": "GetComics"}`
- `POST /search` — searches GetComics for `want: "read"` or `want: "comic"` (supporting `series`, `issue`, `volume`, `year`, and `title`, filtering multi-issue packs on `want: "comic"`, and returning empty offers for `"listen"`) with Robin-friendly filenames and local `/files/<id>` links. Before answering, it reads the first bytes of up to three best matches (for at most 20 seconds) to label them `.cbz` or `.cbr` correctly. For comics it also sends `series`, `issue`, `volume` and `year`, taken only from the post title
- `GET /files/<id>` — resolves the GetComics/MediaFire/Pixeldrain mirror on demand, verifies ZIP/RAR comic headers, and streams the `.cbz`/`.cbr` back to Flicker. Answers `502` if the file is not the type that was offered; searching again corrects it

## Tests

```bash
cargo test
```

## Notes vs. the Original Python Version

- Self-contained native binaries (no Python virtual environment or Playwright installation required).
- `downloads/` is created automatically on startup.
- Download requests use a 30s connect timeout without a total-transfer timeout so large `.cbz`/`.cbr` archives do not time out mid-download.
- `content-disposition` parsing supports RFC 5987 `filename*=UTF-8''...`, quoted `filename="..."`, and unquoted `filename=...`.
- The `check_updates` setting is preserved in `config.json` and both settings UIs for compatibility, though checking the upstream Python repo is intentionally omitted.

## License

MIT — see [LICENSE](LICENSE).
