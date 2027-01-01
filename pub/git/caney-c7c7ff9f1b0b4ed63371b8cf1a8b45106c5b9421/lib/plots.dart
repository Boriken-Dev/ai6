/// Plots over data the app holds: [IntensityGrid], a dense grid of cells drawn through a colour ramp, [SeriesPlot], a line, an
/// area or a band between two series, with a range the person brushes and adjusts, and [BarPlot], bars for labelled values. Colours come from the theme, words from [PlotWords].
library;

export 'src/plots/bar_plot.dart' show BarPlot, BarSeries;
export 'src/plots/intensity_grid.dart' show IntensityGrid;
export 'src/plots/plot_axis.dart' show PlotAxis, PlotTick;
export 'src/plots/plot_ramp.dart' show PlotRamp;
export 'src/plots/plot_words.dart';
export 'src/plots/series_plot.dart' show PlotRange, SeriesPlot;
