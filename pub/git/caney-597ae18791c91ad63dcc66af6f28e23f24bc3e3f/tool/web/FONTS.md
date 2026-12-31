# `dart run caney:fonts`: the web engine's fallback fonts and a monospace face

Runs in an app that has caney, in the app's folder, and is plain Dart. An unknown argument prints the usage.

A web build asks Google's font host for a script the app's fonts lack, unless the fonts are in the build; caney's bootstrap
asks the build for them ([AGENTS.md](AGENTS.md), "Fallback fonts"). This command puts them into the app's `web/`, which
`flutter build web` copies. It puts a monospace face there too (below).

```
dart run caney:fonts                     # says how many files and bytes are missing, and from where
dart run caney:fonts --yes               # fetches them into web/assets/fonts/fallback/
dart run caney:fonts --only ja,emoji --yes
dart run caney:fonts --only monospace --no-roboto --yes       # the monospace face alone
dart run caney:fonts --from ../mirror --yes                    # copies them from a folder
dart run caney:fonts --digests fonts.sha256 --write-digests --yes   # fetches, and writes the list
dart run caney:fonts --digests fonts.sha256 --yes              # fetches, and holds every file to it
```

| Option | |
| --- | --- |
| `--to FOLDER` | The web folder, default `web`. `build/web` puts them into a build already made |
| `--only NAMES` | Scripts as the list names them (`arabic`, `jp`, `old-turkic`, `emoji`) or languages it prefers a font for (`ja`, `ko`, `zh`, `zh-HK`). Roboto goes with any of them: the engine asks for it wherever the app has none of its own. A name it does not know prints those it does. `monospace` names the face alone, which goes with any name |
| `--no-roboto` | Leaves Roboto out, for an app that has one of its own: the engine asks for none where the app's `pubspec.yaml` has a font family named exactly `Roboto` |
| `--no-monospace` | Leaves the monospace face out, for an app that writes nothing in `monospace` (caney's command line, secret, diff, code and terminal do) |
| `--from SOURCE` | Default `https://fonts.gstatic.com/s/`. Another host with the same paths (it starts with `http://` or `https://`), or else a folder that holds the files by those paths (`notosans/v36/<name>.ttf`): they are copied, and no host is asked. The face is taken by `monospace/regular.ttf` and `monospace/bold.ttf` there; without `--from` it comes from its own project on GitHub |
| `--flutter ROOT` | Default: the Flutter the app's `package:flutter` is from |
| `--digests FILE` | The SHA-256 each file has to have (below) |
| `--write-digests` | With `--digests` and `--yes`: writes `FILE` |
| `--yes` | Fetch or copy. Without it nothing is written, and of a host only the size of each missing file is asked |

- The list of files is that of the engine of the app's own Flutter (728 files, some 36 MB, for the pinned one), so run it again
  after a Flutter update. It needs the web SDK (`flutter precache --web`).
- A file that is there is left as it is. One is put there only when it is whole: the length the source gave, and for a `.woff2`
  the length it says itself.
- A file the source lacks is named and left out: the engine gets a 404 for it, and its glyphs show as the missing-glyph box.
- Their licence is written beside them as `Noto fonts.txt` and `Roboto font.txt` (both SIL OFL 1.1). Give that folder to
  `caney:notices` with `--texts` ([NOTICES.md](NOTICES.md)).
- Exit codes: 0 all there, 1 something to take, not taken or not as the list says, 2 a wrong argument, a folder or a list that
  is not there, or a Flutter without its web engine. Without `--yes` it so serves as a check.

## The monospace face

A browser page has no `monospace` face: letters in it are not of one width. The command puts JetBrains Mono 2.304 without
ligatures (SIL OFL 1.1), regular and bold, 420 kB, into `web/assets/fonts/monospace/`, with `JetBrains Mono font.txt` for
`caney:notices --texts web/assets/fonts/monospace`. It is taken by default, as caney's own pieces write in `monospace`; the dry
run names it apart, with its size.

A page takes it only where `web/flutter_bootstrap.js` says so, so a page without the files asks for none:

```js
caneyStart({ monospace: true });
```

- Its files are asked as the engine's are, below `<base href>`, and given the family `monospace` before the app's `main`: the app
  names nothing, and its windows have it too. The content security policy of [AGENTS.md](AGENTS.md) allows it.
- The first frame waits for them 500 ms at most once the engine is ready; later ones are taken in and the text is laid out
  again. One that does not load, or is no font, is one warning in the console, and the app starts.
- It has ASCII and Latin, most Greek and Cyrillic, box drawing, blocks and the Powerline symbols. It has no braille: the
  terminal draws its own, and elsewhere it is a fallback font's.
- A file already there is left: an app puts a face of its own as `regular.ttf` and `bold.ttf`.
- What is taken has to have the SHA-256 in the command's source. With `--digests` the list has its two lines too, as
  `monospace/regular.ttf` and `monospace/bold.ttf`.

## Digests

`FILE` is plain text, one line a font, as `sha256sum` writes it: `<sha256>  <path>`, the path as the engine asks for it, below
`assets/fonts/fallback/`. The app keeps it in its repository.

- With it, every file placed and every file already there has to match. One that does not is named: it is not placed, and one
  already there is left for you to remove. A file the engine asks for that the list does not name is named too, and not
  taken. Each ends with exit code 1.
- Lines for paths this run does not ask for are not looked at.
- `--write-digests --yes` takes what is missing and writes `FILE` for the files this run asks for, those of this Flutter
  narrowed by `--only`, from what is then in the folder. Nothing is checked against the old list: **the diff of `FILE` is the
  review** after a Flutter update. It says how many lines are new and dropped, and names a path whose bytes are not those the
  old list had. It is not written when a file could not be taken.
- An app built with two Flutters keeps a list for each, or joins the two by hand: a check passes over the extra lines.
