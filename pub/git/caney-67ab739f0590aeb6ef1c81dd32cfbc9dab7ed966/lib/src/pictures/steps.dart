/// Quantised decode steps in physical pixels (1x and 1.5x per octave) so dragging a window does not decode again at every
/// pixel while keeping decoded memory close to the drawn box.
const List<int> pictureSteps = [
  32,
  48,
  64,
  96,
  128,
  192,
  256,
  384,
  512,
  768,
  1024,
  1536,
  2048,
  3072,
  4096,
  6144,
  8192,
];

/// Returns the smallest step in [pictureSteps] that covers [pixels], clamped to [max].
///
/// Non-positive values return the smallest step (32); non-finite values return [max].
int pictureStep(double pixels, {int max = 4096}) {
  assert(max > 0);
  if (!pixels.isFinite) return max;
  if (pixels <= pictureSteps.first) {
    return pictureSteps.first < max ? pictureSteps.first : max;
  }
  for (final step in pictureSteps) {
    if (step >= max) return max;
    if (step >= pixels) return step;
  }
  return max;
}
