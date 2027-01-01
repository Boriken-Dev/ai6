# Plots

## Plots

`package:caney/plots.dart` (also in `caney.dart`): a dense grid of cells drawn through a colour ramp, one series or a band between two, with a range to brush, and [bars](#bars). Numbers in, callbacks out; colours come
from `LookTokens`, words from `PlotWords`, and every value and label is written by the app's `format`.

```dart
class PlotAxis {
  const PlotAxis({double? first, double? last, required String Function(double value) format,
      List<PlotTick> Function(double from, double to, int most)? ticks});   // ticks null: multiples of 1, 2 or 5 times a power of ten
}
class PlotTick { const PlotTick(double at, String label); }
class IntensityGrid extends StatefulWidget {
  const IntensityGrid({required String label, required List<double> values, required int rows, required int columns,   // row after row, from the top
      required PlotAxis rowAxis, columnAxis, valueAxis, double? centre, PlotRamp? ramp,
      String Function(int row, int column, double value)? readout, TextDirection direction = TextDirection.ltr});
}
typedef PlotRange = ({double start, double end});   // in the axis' values
class SeriesPlot extends StatefulWidget {
  const SeriesPlot({required String label, required List<double> values, required PlotAxis axis, valueAxis, bool area = false,
      PlotRange? range, ValueChanged<PlotRange>? onRangeChanged, onRangeSettled, double? position, ValueChanged<double>? onPosition,
      TextDirection direction = TextDirection.ltr});
  const SeriesPlot.band({required String label, required List<double> low, high, required PlotAxis axis, valueAxis,
      PlotRange? range, ValueChanged<PlotRange>? onRangeChanged, onRangeSettled, double? position, ValueChanged<double>? onPosition,
      TextDirection direction = TextDirection.ltr});
}
class PlotRamp { const PlotRamp(List<Color> stops); factory PlotRamp.sequential(LookTokens look); factory PlotRamp.diverging(LookTokens look); Color at(double t); }
class PlotWords { const PlotWords(); static PlotWords of(BuildContext context); /* English getters and methods */ }
class PlotWordsScope extends InheritedTheme { const PlotWordsScope({required PlotWords words, required Widget child}); }
```

- **Data** is a list the plot reads and does not copy (`Float32List`, `Float64List`). A new list object is new data; one changed in place is not looked at again (`Float32List.sublistView(data)` is a new
  object over the same numbers). NaN is missing: the cell shows what is under the grid, the line stops, and neither is a zero. In a grid an infinite value is missing too; in a series it lies at the end of the scale it is past.
- **An axis** goes evenly from `first` to `last`, what the first and the last point, column or row stand for (0, 1, 2 when null); `last` may be the lesser, as for a spectrogram whose top row is the highest
  frequency. For values they are the ends of the scale, the data's own when null (a series rounds those outward, and an `area` has 0 in them). Labels that would touch are left out. The plots know no
  time: `ticks` puts labels at half minutes or at the first week of a month.
- **Ramps.** `sequential` goes from a step off the ground (`surface`), so a least value is not taken for a missing one, to the accent. With a `centre` the grid takes `diverging`, a second hue through a neutral to the
  accent, the centre in the middle and as far to one end as to the other. Colours are mixed in OKLab. Each ramp changes in lightness all the way; the two ends of a diverging one differ in lightness too, but its
  small values on one side and the other do not in grey: the readout says which. The second hue is orange or blue, whichever is away from the accent, and stays apart from it under the three
  colour blindnesses (simulated in the tests). A ramp of the app's own is used as given.
- **The grid's image** is made once for its data, ramp and scale, one pixel a cell, in parts of 2,048 a side, and comes a frame or more after the first build; while a new one is made the old one stays. A pan or a zoom draws it again. Cells
  of 6 pixels and more have a gap between them. Where cells are smaller than pixels their colours are averaged, so a single one may be faint until it is zoomed to.
- **A series** with more than two points a pixel is drawn by the least and the greatest of each pixel's, found in a summary made once when the data changes, so no peak is lost and no frame walks all of the points. The readout then
  says both ends.
- **A band** (`SeriesPlot.band`) fills the room between `low` and `high`, two series of the same length: a waveform's least and greatest
  sample, or a value and its spread. NaN in either stops the band. A pair given backwards is drawn the right way round, and an infinite
  value lies at the end of the scale. The scale is of both, rounded outward, with no 0 forced in. Many points in one pixel show the least
  of the lows and the greatest of the highs, and the readout says both with the words a pixel already uses. `high` is null on a series.
- **Zoom and pan** belong to the plot, which tells nobody: Ctrl (Cmd) and the wheel, a pinch, or `+` and `-`, with `0` for all of it; the wheel (Shift for sideways), two fingers, or a drag that has no other use. A wheel or a drag the plot has no use
  for, up and down over a series or past the end of a pan, goes on to the page.
- **Range.** `range` and `position` are the app's, as a `Slider`'s value: it is told and gives the new one back, rounded if it likes, or nothing moves. A drag over the plot brushes a new range; its handles are 24 pixels wide to a pointer, also when they
  are next to each other, and a held one follows the pointer past the end and back. **Handles do not cross**: one stops at the other. `onRangeSettled` comes at the end of a drag and after each key.
  With `onRangeChanged` null the range is only shown.
- **Position.** A press asks for one, and a drag does where no range is brushed. With `onPosition` null the plot keeps a place of its own for the readout, and `position` is only marked. A new `position` works out and draws no curve again.
- **Keys.** A grid is one Tab stop: arrows move a cell, Shift ten, Home and End to the ends of the row, with Ctrl (Cmd) of the grid. A series has the position, then the start and the end as Tab stops: Left and Right go to
  the next round step, a hundredth of what is in view or a point where that is more, Shift ten times that, Home and End to the ends. What the keyboard moves is brought into view.
  With `Steering.arrows` all of this begins with OK and ends with it (`lib/src/shell/ARROWS.md`).
- **The readout** is a line under the plot with what is at the pointer, else at the keyboard's place (a touch puts it where it presses), else the range. A screen reader is told the pointer's as a live region, the grid's cell as the focused node (on
  a phone with actions for the next and the previous column and row), and the position and the handles as sliders with a value to adjust.
- **Right to left** text turns the readout's line and nothing of the plot: time and frequency go from left to right in every language. `direction: TextDirection.rtl` turns the columns or the axis, as for a calendar.
- With no bounded size a plot is 640 by 240; in a small one the readout, the labels under it and those beside it are left out in turn.
## Bars

```dart
class BarSeries { const BarSeries({String name = '', required List<double> values, Color? color}); }
class BarPlot extends StatefulWidget {
  const BarPlot({required String label, required List<String> labels, required List<BarSeries> series,
      required PlotAxis valueAxis, bool stacked = false, TextDirection direction = TextDirection.ltr});
}
```

```dart
BarPlot(
  label: 'Orders',
  labels: const ['Jan', 'Feb', 'Mar'],
  series: const [BarSeries(values: [3, double.nan, 7])],
  valueAxis: PlotAxis(format: (value) => '${value.round()}'),
)
```

- Each series has a value for each label. NaN, or one that is not finite, is missing: no bar, and the readout says `no value`.
  A zero is a line at the base. A bar is at most 64 logical pixels wide.
  Lists are data as in the other plots: one changed in place is not looked at again.
- **The scale always has 0 in it.** Its ends are the data's, rounded outward; `valueAxis.first` and `last` widen or narrow them,
  never past 0. Values below 0 hang below the base. `valueAxis.ticks` places the labels.
- **Several series** stand beside each other, or with `stacked` on each other, those below 0 downwards. A legend above names them
  in the order they stand; it is left out in a small plot, and names that have no room are not shown. The readout names them all.
  Colours are the accent and hues apart from it, or each series' `color`. With one series `name` may be empty.
- **Labels** under the bars are picked evenly so that none touches another, and one longer than its room is cut with `…`.
- **Many bars**: under 1.5 pixels a bar, each pixel shows the longest of those that share it, up and down, so no peak is lost.
  There is no zoom.
- **The value** is told in the line under the plot: at the pointer, at a touch or a sideways drag, and at the keyboard's place,
  with `total` for a stack. Keys: left and right (10 with Shift), `Home`, `End`; with `Steering.arrows` after OK.
- **A screen reader** hears `label. 3 values, least Jan: 3, greatest Mar: 7, 1 missing` and a slider, `Position`, whose value
  it adjusts bar by bar. With `stacked` a value is a stack, and a missing one is a label with no value at all.

- Tests: `flutter test test/plots`; goldens `test/goldens/plots_*.png` by `test/plots/plots_golden_test.dart`. All but the ramp's and the goldens passed once in headless Chrome 159, from copies right under `test/`.
