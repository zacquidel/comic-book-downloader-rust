# Repository Guide (`CB-Downloader-Rust`)

## Ecosystem Role & Boundaries

This repository (`zacquidel/comic-book-downloader-rust`) is a standalone GetComics.org downloader (desktop GUI + CLI) that also serves as an optional **Flicker custom source connector**.

It is **not** part of Robin core. Keep the three-repo MidwestHarbor ecosystem split strict:

- **Robin (`MidwestHarbor/robin`):** Local library, file identity, readers (EPUB/PDF/CBZ/CBR), audio player, per-user progress/marks/shelves, Book Clubs, accounts, wishlist UI, and HTTP extension client. Never add scrapers or downloaders into Robin core.
- **Plumage (`MidwestHarbor/plumage`):** Global world catalog (works/editions you do not own), search/ranking, edition metadata, and public discovery cues.
- **Flicker (`MidwestHarbor/flicker`):** File acquisition / downloading (ebooks, audiobooks, comics), upstream source connectors, download-client handoff, and owner approval rules.
- **This repo (`CB-Downloader-Rust`):** Standalone GetComics tool + Flicker custom source connector (`comic-book-downloader flicker`). Do not duplicate Flicker's core orchestration, approval queues, or Robin's library/scanner logic here.

## Contracts to Preserve

1. **Robin-friendly comic naming (`src/utils.rs`, `src/index.rs`):**
   - Format single issues as `Series (StartYear) #NNN (IssueYear).cbz` when the series start year is known (so Robin's `infer_comic_series_from_filename` keeps multi-year runs in one volume instead of splitting by year), or `Series #NNN (Year).cbz` / `Series #NNN.cbz` when only the issue year or no year is known.
   - Zero-pad whole issue numbers to 3 digits (`#001`, `#012.5`), omit `(Unknown)`, and strip underscores / invalid filename characters.
2. **Flicker Custom Source protocol (`src/flicker.rs`, matching `MidwestHarbor/flicker` `CONNECTORS.md`):**
   - `GET /hello` → `{"name": "GetComics"}`
   - `POST /search` → accepts `want: "read"` and `want: "comic"` (with optional `series`, `issue`, `volume`, `year`, `title`), returns `{"offers": []}` for `want: "listen"`, returns `5xx` on upstream failure (never an empty list on error), filters multi-issue packs on `want: "comic"`, and returns relative `/files/<id>` URLs on the connector's own origin.
   - Offer facts (`series`, `issue`, `volume`, `year`, file name) come only from the post, never from the request. Put a series start year in `volume`, not in a comic offer's title or file name, because Flicker reads two years as a conflict.
   - Check the real archive type of the best matches during a search. Leave `format` out when it is unknown, and never stream a file under the wrong extension.
   - `GET /files/<id>` → resolves mirrors on demand, sniffs leading ZIP/RAR magic bytes (rejecting HTML pages), and streams the archive.
   - Support optional `Authorization: Bearer <key>` auth.

## Safety & Hygiene

- Never commit real comic files/covers, local `config.json`, tokens/keys, or personal server/network details.
- Run `cargo test` and `cargo build --bins` before committing.
