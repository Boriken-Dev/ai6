/// Differences between two texts: [compareTexts] compares them, [readDiff] reads a unified diff, and both give the same list
/// of lines. [changedParts] is what changed within a line.
library;

export 'src/diff.dart'
    show
        DiffEnding,
        DiffKind,
        DiffLimit,
        DiffLimits,
        DiffLine,
        DiffMove,
        DiffOnly,
        TextDiff,
        changedParts,
        compareTexts;
export 'src/diff_fold.dart' show DiffRow, foldDiff;
export 'src/diff_read.dart' show readDiff;
