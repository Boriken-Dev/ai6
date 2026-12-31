/// Pictures from anywhere, refused when too large to decode and decoded no larger than drawn: [AppPicture]. A
/// person's own, before they are sent: [picturesAmong], [fitPicture], [PictureRow]. See `src/pictures/AGENTS.md`.
library;

export 'src/pictures/fetches.dart' show PictureFetcher;
export 'src/pictures/fit.dart'
    show
        FitAnswer,
        FittedPicture,
        NamedPicture,
        PictureUnfit,
        fitPicture,
        picturesAmong;
export 'src/pictures/limits.dart'
    show PictureFailure, PictureFailureKind, PictureLimits;
export 'src/pictures/picture.dart' show AppPicture, PictureWebMode;
export 'src/pictures/row.dart' show PictureRow;
