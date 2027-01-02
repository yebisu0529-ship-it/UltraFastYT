# Layout of the interface

Read this before you add or change a page. It says where things stand and which code decides it.

## The idea

Everything on a page starts on one vertical line: its name, its text, its covers. The brand and the search field above it, and the glyphs and names in the sidebar, keep lines of their own from the top of the window to its foot.

Space says what belongs together. A box or a line appears only around something that is a pane of its own, such as the lyrics, the queue, a dialog or glass. The accent color means "plays now" or "chosen", and nothing else.

## Where the numbers live

Views do not write their own distances. They take them from two modules in `crates/rytm-gpui/src/components`.

| You need | Use |
|---|---|
| A distance | `page::space`: 2, 4, 8, 12, 16, 24, 32, 40. Use 2 to 8 inside a thing, 12 to 24 between things, 32 and 40 between the parts of a page. |
| The width and the sides of a page | `PageFrame::new(app.content_width(window))`. It gives `margin`, `column`, `top`, `lead`, `gutter` and `section`. |
| A page that scrolls as a whole | `frame.begin(..)` |
| The name of a page and the buttons beside it | `PageHeader`, `page_button`, `main_button` |
| A heading inside a page | `parts::heading` |
| One of a few views | `parts::segments` with `segment` |
| Filters | `parts::chip` |
| Songs under each other | `parts::rows` with `row`: 56 high with a cover of 40, or 48 with a cover of 32. What can be pressed at the end of a row is `ROW_TOOL` large. |
| A name that may need two lines | `parts::Title`. It never leaves a single letter on the second line. |
| Covers with a caption | `parts::card`, `picture`, `play_disc`, `caption` |
| Corners | `parts::corners` |
| A part that the keyboard can press | `parts::pressable` |
| The room for a dialog | `page::Bars`. A dialog stands between the title bar and the dock and cuts through neither. |
| A setting | `setting` in `views/settings.rs`: its name and one line about it at the left, one control at the right. On and off is a `toggle`, one of a few values `choices`, an amount a `stepper`, something to do `act`. |

Text is 12 for details, 14 for body text and names of songs, 16 for headings, 24 for the name of a page, and 32 or 40 for the name of an album or artist. Lyrics keep their own sizes. Controls are 32 high. Small buttons inside a row are 28 square.

## Rules

1. Left and right edges line up within a page and between pages. Text in a column starts under its heading.
2. A surface under the pointer, or under what plays, reaches 8 beyond its content. Nothing else has a surface.
3. A wider window shows more, not wider gaps: more columns, one more fact per song, a second pane. A narrower one hides the less important first. Every function stays reachable at every width.
4. The eye never jumps more than about 600 px from a name to its number. Put a column between them, or split the list in two.
5. Nothing is cut in half at the edge of a pane. Rows end whole, or they fade.
6. Glass themes keep plates and edges around panes and cards. All themes, the light ones too, keep enough contrast.

## Widths

| Window | What changes |
|---|---|
| below 600 | Only glyphs are left in the title bar. |
| below 640 | The sidebar shrinks to its glyphs and the dock takes two rows. |
| from 820 | The brand takes the width of the sidebar, so the search starts on the line of the page. |
| from 960 | The search field has room for its text. |
| from 1056 | The play button stands in the middle of the window. |
| from 1280 | The queue and the assistant stand beside the page. In a narrower window, and always over a video, they lie over it. |
| from 1536 | The dock names the output. |
| from 1920 | The page stops growing at 1632 px and stays in the middle. |

The rules for the dock are in `components/dock/layout.rs`, those for the drawers in `UltraFastApp::side_pane`. Tests walk through all widths, so a change that makes two parts overlap fails there first.

## Before you finish

Look at the page at 960 x 1000, 1280 x 820 (the first start), 1536 x 864, 1920 x 1040 and 2560 x 1400, and check that nothing breaks at 640 and 480. Look at it in Japanese and English, in one dark, one light and one glass theme, and with a pane open beside it.
