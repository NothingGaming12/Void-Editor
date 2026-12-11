# Title bar: the close cross, centred

`before-after.png`: the custom title bar's maximise and close buttons with the
pointer on Close (`--screenshot-ui titlebar-hover-close`), at 100, 125, 150 and
200 % (`--zoom`, top to bottom), enlarged with nearest-neighbour scaling (6x,
5x, 4x, 3x). Left: `main` (b057466). Right: this branch. Both were taken on the
same Hyprland session with the same settings (Title bar: Custom).

## What was wrong

1. **The window buttons hung outside the window.** `egui::MenuBar` takes the
   whole width of the bar's row, so the right-to-left block after it (Export and
   the window buttons) started one item spacing (6 pt) past the window's right
   edge. The close button lost its last 6 pt: its red area was 33 px wide at
   100 % instead of 40, and the cross, centred in the full button, sat 3.5 to
   6.5 px right of the middle of what shows. A click in the window's top-right
   corner missed the button. This was in shared code, so Windows had it too.
   Fix: `panels::menu_bar` lays that block out in the bar's own rect.
2. **The cross was centred on the wrong box.** It was centred in the button's
   rect as laid out: 31 pt high (the bar's 1 pt separator lies under it), often
   starting on a fraction of a pixel (the window is rarely a whole number of
   points wide), with the window's 1 px hairline painted over its top row and
   last column. At 125 % and 200 % that left the cross a pixel high, at 150 %
   half a pixel off. Fix: `titlebar::glyph_box` is what shows of the button
   (inside the hairline, above the separator), and `icons::place_centred` puts
   the glyph's *ink* in its middle to the physical pixel, trying a pixel
   smaller or larger glyph when the nominal size can't be centred. The fill
   is drawn on whole pixels (`titlebar::snap_to_pixels`).

## Measured on the screenshots

Offset of the cross's ink from the centre of the visible red area, physical px
(+ is right / down):

| Scale | Visible red, before / after | `main` | this branch |
|---|---|---|---|
| 100 % | 33 / 39 px wide | +3.5, 0 | +0.5, 0 |
| 125 % | 42 / 49 px wide | +4.0, -1.0 | 0, -0.5 |
| 150 % | 50 / 59 px wide | +5.5, -0.1 | 0, -0.1 |
| 200 % | 67 / 79 px wide | +6.5, -0.5 | 0, 0 |

The half pixel left at 100 % and 125 % is not a placement error: there, the
visible box's width and height need opposite pixel parities (39 x 30 px at
100 %), and a square, symmetric cross can't be exact on both axes. The test
`titlebar::tests::window_button_glyphs_sit_in_the_middle_at_every_scale` checks
the cross against the same geometry (normal and maximised windows, window
widths that are and aren't whole points) at all four scales: at most half a
pixel in all.
