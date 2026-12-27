# Brand marks

SVG masters, drawn 2026-10-30 by Claude (Anthropic, `claude-sonnet-5-5`) as plain geometry: paths,
circles, ellipses and stroked lines, with no fonts, no raster tracing and no stock or reference
art. Each is a 1024 px square with padding, with a separately tuned `small` drawing.

| Mark | Files | Concept it derives from | Where it is used |
| --- | --- | --- | --- |
| Outer Office | `outer-office-{master,small}-*.svg` | Two slanted O letters in a round bore with long, uneven rifling (six blades in the master, four in the small drawing) | The app's icons on every platform, its wordmark, splash and notices |
| AI6 | `ai6-{master,small}-*.svg` | Flat shield badge with a serifed I so it never reads A6; the master adds a three-node coordination detail | The documentation site's logo and favicon |
| AI6 seal | `ai6-seal-master-*.svg` | Ring seal, no lettering | Large art in the documentation, never an icon |
| Universal Exports | `universal-exports-{master,small}-*.svg` | Globe; the master adds a two-line sans wordmark drawn as strokes, the small drawing is the globe alone | The documentation |
| Moneypenny | `moneypenny-{master,small}-*.svg` | Simplified profile with one hair cut | Nowhere: she keeps her portrait, `moneypenny-128.png` |

Variants: `dark` (for dark backgrounds: ivory and gold), `light` (navy) and `mono` (one colour,
`#000000`, recoloured where it is used). Backgrounds are transparent; the same geometry is used
in every variant. A picture shown at 48 logical pixels or less takes the `small` drawing.

Rules: no numeral 7 anywhere, no gun-shaped controls, no MI6 crest or credential look.

## Exports

[`tool/brand_icons.dart`](../../tool/brand_icons.dart) makes every raster and copy from these
masters. After a change to a master or to the script, from `clients/outer-office`:

```sh
flutter test tool/brand_icons.dart        # writes them
flutter test test/brand_icons_test.dart   # fails when one no longer matches its master
```

Do not edit an export by hand. On an app icon the `dark` variant sits on a navy tile
(`#10224A`), so that one picture reads on a light and on a dark surface.

| Export | Made from | Sizes, px |
| --- | --- | --- |
| `outer-office-mark.png` (the wordmark; the theme tints it) | OO small, mono | 144 |
| `outer-office-notice.png` (Windows' notices; one colour, `#A8843A`) | OO small, mono | 96 |
| `web/favicon-16.png`, `favicon-32.png`, `favicon.png` | OO small, on a tile | 16, 32, 48 |
| `web/icons/Icon-*.png` (installed web app) | OO master, on a tile | 192, 512 |
| `web/icons/Icon-maskable-*.png` (also Apple's touch icon) | OO master, full square, the mark inside the middle 80% | 192, 512 |
| `web/index.html`, the splash's inline mark | OO small, mono, in the splash's colour | vector |
| `windows/runner/resources/app_icon.ico` | OO small to 48, master above, on a tile | 16, 20, 24, 32, 40, 48, 64, 96, 128, 256 |
| `linux/icons/hicolor/*/apps/Dev.Boriken.OuterOffice.png` | the same | 16, 24, 32, 48, 64, 128, 256, 512 |
| `export/macos/AppIcon.appiconset/` | OO on macOS's grid (a tile of 824 in 1024) | 16 to 1024 |
| `export/android/res/` | OO: launcher, adaptive foreground and its colour, and the white status bar icon `ic_stat_outer_office` | mdpi to xxxhdpi |
| `docs/assets/ai6-128.png`, `favicon.png` | AI6 small, dark | 128, 48 |
| `docs/assets/ai6-seal-*.svg`, `universal-exports-*.svg` | the seal and the globe, masters | vector |

The app has no `macos/` or `android/` folder yet, so those two sets wait under `export/`: a
macOS runner takes `AppIcon.appiconset` as `macos/Runner/Assets.xcassets/AppIcon.appiconset`, an
Android one takes `res/` over its `app/src/main/res`.
