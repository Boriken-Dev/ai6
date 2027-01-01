# caney_core

The words, brand, chord text and link measurement of an app on [caney](https://github.com/Boriken-Dev/caney), in plain Dart: a program in a
terminal says what the Flutter app says, from the same word packs, reads the same chord text, and measures a link without pulling in Flutter or a player.

```yaml
dependencies:
  caney_core:
    git:
      url: https://github.com/Boriken-Dev/caney.git
      path: packages/caney_core
      ref: <commit>
```

A Flutter app needs no line for it: `package:caney/appearance.dart` exports what an app uses.

The API is in [AGENTS.md](AGENTS.md). Language names are from the Unicode CLDR, under the
[Unicode License v3](https://www.unicode.org/license.txt); the rest is MPL-2.0, as caney is.
