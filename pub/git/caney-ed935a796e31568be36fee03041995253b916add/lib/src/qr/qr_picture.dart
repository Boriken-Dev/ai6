import 'package:flutter/widgets.dart';
import 'package:qr/qr.dart';

/// [data] as a QR code: black on white in every theme, with the empty edge of 4 modules a reader wants.
///
/// The modules are whole pixels of the screen, so no seam shows between two; the code is as large as that allows in
/// [size] and in the middle of it.
class QrPicture extends StatefulWidget {
  const QrPicture(
    this.data, {
    super.key,
    required this.label,
    this.size = 220,
    this.tooLong,
  });

  final String data;

  /// What a screen reader says: what the code is for. Not [data], which may be a secret.
  final String label;

  final double size;

  /// Drawn where [data] is more than a QR code holds (2,331 bytes); nothing when null.
  final Widget? tooLong;

  @override
  State<QrPicture> createState() => _QrPictureState();
}

class _QrPictureState extends State<QrPicture> {
  late QrImage? _image = _encode();

  QrImage? _encode() {
    try {
      return QrImage(
        QrCode.fromData(
          data: widget.data,
          errorCorrectLevel: QrErrorCorrectLevel.M,
        ),
      );
    } on InputTooLongException {
      return null;
    }
  }

  @override
  void didUpdateWidget(QrPicture old) {
    super.didUpdateWidget(old);
    if (old.data != widget.data) _image = _encode();
  }

  @override
  Widget build(BuildContext context) => switch (_image) {
    null => widget.tooLong ?? const SizedBox.shrink(),
    final image => Semantics(
      image: true,
      label: widget.label,
      child: CustomPaint(
        size: Size.square(widget.size),
        painter: _QrPainter(image, MediaQuery.devicePixelRatioOf(context)),
      ),
    ),
  };
}

class _QrPainter extends CustomPainter {
  _QrPainter(this.image, this.ratio);

  final QrImage image;
  final double ratio;

  static const _edge = 4;

  @override
  void paint(Canvas canvas, Size size) {
    canvas.drawRect(
      Offset.zero & size,
      Paint()..color = const Color(0xFFFFFFFF),
    );
    final across = image.moduleCount + 2 * _edge;
    final whole = (size.shortestSide * ratio / across).floorToDouble() / ratio;
    final side = whole > 0 ? whole : size.shortestSide / across;
    final left = _onPixel((size.width - side * image.moduleCount) / 2);
    final top = _onPixel((size.height - side * image.moduleCount) / 2);
    final dark = Paint()
      ..color = const Color(0xFF000000)
      ..isAntiAlias = false;
    for (var row = 0; row < image.moduleCount; row++) {
      for (var column = 0; column < image.moduleCount; column++) {
        if (!image.isDark(row, column)) continue;
        final from = column;
        while (column + 1 < image.moduleCount &&
            image.isDark(row, column + 1)) {
          column++;
        }
        canvas.drawRect(
          Rect.fromLTWH(
            left + from * side,
            top + row * side,
            (column - from + 1) * side,
            side,
          ),
          dark,
        );
      }
    }
  }

  double _onPixel(double at) => (at * ratio).roundToDouble() / ratio;

  @override
  bool shouldRepaint(_QrPainter old) =>
      old.image != image || old.ratio != ratio;
}
