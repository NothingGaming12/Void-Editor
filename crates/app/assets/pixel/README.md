# Artwork of the Cozy Pixel look

| File | Source | Licence |
|---|---|---|
| `galmuri7.txt`, `galmuri9.txt` | [Galmuri](https://github.com/quiple/galmuri) 2.40.3, Copyright (c) 2019-2025 Lee Minseo. The bitmaps of Galmuri7 and Galmuri9 as text (Latin letters, figures and signs only), unchanged pixel by pixel | SIL OFL 1.1 (`Galmuri-LICENSE.txt`) |
| `icons.txt` | drawn for Void Editor, pixel by pixel | GPL-3.0-or-later, like the rest |

Every icon is drawn twice, 8 x 8 and 10 x 10 art pixels, and shown in the drawing nearest to the size it has in the default look; it is never reduced, or stretched by a fraction. One letter is one art pixel: `#` takes the colour an icon is asked for, `a g r b y` are the theme's accent, success, danger, info and warning colours. Everything else in the look (frames, keys, wells) is computed in `crates/app/src/looks/pixel` from the theme's colours.
