# InnerTube fixtures for search, artist and album pages

Captured 2026-12-22 from `music.youtube.com/youtubei/v1` with the client context, headers and key of `crates/rytm-innertube/src/music.rs` (WEB_REMIX 1.20250609.01.00). The requests were anonymous: no cookies, no sign-in.

Each file is a subset of one real response with its nesting kept. Two things differ from the original:

- Session, tracking, menu and styling keys are removed, and lists are cut to a few items.
- Artist and album `description` text is cut to 40 characters.

`ja` means `hl=ja, gl=JP`. `en` means `hl=en, gl=US`.

## Search

| File | Request | Expected |
|---|---|---|
| `search_all_ja_top_artist.json` | `search` `{"query":"米津玄師"}` | Top result: artist `UCC_OGcKdYY-aWFvVMFVGbzw`, shuffle `RDAOkgC1iDAF0gy_j4DIpgz7ew`, radio `RDEMkgC1iDAF0gy_j4DIpgz7ew`. Albums: `MPREb_ipuNgUBADKP`, `MPREb_kH0IloslCQi` (no play button). Artist row: `UCkY6iS6aXuwSbquSCcDODGQ`. The episode row must not become a song by "2024/08/11". |
| `search_all_en_top_album.json` | `search` `{"query":"Kendrick Lamar GNX"}` | Top result: album `MPREb_wCND3crJyDP` (explicit), playlist `OLAK5uy_lONzr2WDx7bOXJWJNC1YloDy76sCBUHyw`. The album appears only in the card. The NFL video row links to a `USER_CHANNEL`. The `MPSP...` podcast row is neither an album nor a playlist. |
| `search_filter_albums_ja.json` | same query, `"params":"EgWKAQIYAQ%3D%3D"` | One `musicShelfRenderer` with 3 albums. |
| `search_filter_artists_en.json` | `{"query":"Kendrick Lamar","params":"EgWKAQIgAQ%3D%3D"}` | One `musicShelfRenderer` with 3 artists. |

## Artist and channel (`browse`)

| File | `browseId` | Expected |
|---|---|---|
| `artist_ja.json` | `UCC_OGcKdYY-aWFvVMFVGbzw` | 3 songs. The third credits 米津玄師 `UCC_OG...` and 宇多田ヒカル `UCfDndVwpf3tOF-vDmFQveog`. Shelves アルバム (2, no "more"), シングルと EP (2, "more" = `MPADUCC_OGcKdYY-aWFvVMFVGbzw` + `ggMIegYIAhoCAQI%3D`), おすすめのアーティスト (2). |
| `artist_en.json` | `UCprAFmT0C6O4X0ToEXpeFTQ` | Same structure in English. The first song credits Kendrick Lamar & SZA. |
| `artist_official_channel_ja.json` | `UCUCeZaZeJbEYAAzvMgrKOPQ` | The same artist through the official channel ID. The radio button is a `watchPlaylistEndpoint` here and a `watchEndpoint` in `artist_ja.json`. |
| `user_channel_en.json` | `UCDVYQ4Zhbm3S2dlz7P1GBDg` | A plain channel: `musicVisualHeaderRenderer`, no songs, no play or radio button. |
| `artist_discography_singles_ja.json` | `MPADUCC_OGcKdYY-aWFvVMFVGbzw` + the params above | `gridRenderer` with 3 cards (36 in the full response, no continuation). |

## Album (`browse`)

| File | `browseId` | Expected |
|---|---|---|
| `album_ja_greyed_out.json` | `MPREb_kH0IloslCQi` | BOOTLEG, rows 1, 2, 4 and 9 of 14. Rows 1 and 9 are greyed out (Premium only). Row 4 links two artists. Row 9 names two artists without links. |
| `album_en_many_artists.json` | `MPREb_kvF2OjEx8UG` | Rows 1, 2, 3 and 9 of 14, all explicit. Header artists: Kendrick Lamar & SZA. Rows 2 and 9 carry music-video IDs `JQbjS0_ZfJ0` and `VwAnsAUYnw4`. Row 3 links three artists, row 9 four. |
| `album_en_as_vlolak_playlist.json` | `VLOLAK5uy_kJsSu1D3gBJdjd3XSMD2Fl1gzBdzgJuLQ` | The same four rows without any header. Rows 2 and 9 carry audio IDs `vdXsLt0o_9g` and `GCvj5PNGL34`. `playlistSetVideoId` matches `album_en_many_artists.json` row for row. |
| `browse_empty_page.json` | `VLMPREb_kH0IloslCQi` | HTTP 200 with no content. A page parser must return "not found", not an empty page. |

## Radio (`next`)

| File | Request | Expected |
|---|---|---|
| `next_artist_radio_ja.json` | `{"playlistId":"RDEMkgC1iDAF0gy_j4DIpgz7ew","params":"wAEB"}` | 3 rows (50 in the full response). `longBylineText` links the artists of every row and the album of rows 1 and 3. Row 3 credits なとり and imase. |
