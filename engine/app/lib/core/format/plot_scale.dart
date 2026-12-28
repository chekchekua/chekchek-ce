/// Where the numbers of the server stand on the axis of a chart. A place on the
/// axis is geometry, not a figure: it is never written on the screen, and the
/// ticks are round marks of the axis, so `no-client-accounting` holds.
library;

import 'decimal.dart';
import 'decimal_arithmetic.dart';

/// The axis of a chart: a round range over the values, with its ticks.
class PlotScale {
  PlotScale._(this._from, this._to, this.ticks);

  /// The scale over [values]. With [fromZero] the axis holds zero, as bars must:
  /// their length is the number.
  factory PlotScale.of(Iterable<Decimal> values, {bool fromZero = true}) {
    var low = fromZero ? Decimal.zero : null;
    var high = low;
    for (final v in values) {
      if (low == null || v < low) low = v;
      if (high == null || v > high) high = v;
    }
    low ??= Decimal.zero;
    high ??= Decimal.zero;
    // One value: the axis goes from zero to it.
    if (low == high) {
      if (low.isZero) high = Decimal.fromInt(1);
      if (low > Decimal.zero) low = Decimal.zero;
      if (high.isNegative) high = Decimal.zero;
    }

    final step = _step(high - low);
    final ticks = <Decimal>[];
    var tick = _floor(low, step);
    while (tick < high) {
      ticks.add(tick);
      tick = tick + step;
    }
    ticks.add(tick);
    return PlotScale._(ticks.first, ticks.last, List.unmodifiable(ticks));
  }

  final Decimal _from;
  final Decimal _to;

  /// The round marks of the axis from its start to its end.
  final List<Decimal> ticks;

  /// The place of [value] on the axis: 0 — its start, 1 — its end.
  double place(Decimal value) =>
      double.parse((value - _from).toString()) /
      double.parse((_to - _from).toString());

  /// The most steps of the axis.
  static const _steps = 5;

  /// 1, 2 or 5 of a power of ten: the least step that covers [range] in
  /// [_steps] steps.
  static Decimal _step(Decimal range) {
    var unit = Decimal.fromInt(1);
    bool covers(Decimal step) => step * Decimal.fromInt(_steps) >= range;
    while (covers(unit.movePoint(-1))) {
      unit = unit.movePoint(-1);
    }
    while (!covers(unit)) {
      unit = unit.movePoint(1);
    }
    // `unit` is the least power of ten that covers the range.
    for (final digit in const [2, 5]) {
      final step = unit.movePoint(-1) * Decimal.fromInt(digit);
      if (covers(step)) return step;
    }
    return unit;
  }

  /// The multiple of [step] at or below [value].
  static Decimal _floor(Decimal value, Decimal step) {
    final scale = value.scale > step.scale ? value.scale : step.scale;
    final v = value.rescale(scale).units;
    final s = step.rescale(scale).units;
    // `%` of a `BigInt` is never negative, so this rounds towards the start.
    return DecimalUnits.fromMinorUnits(v - v % s, scale);
  }
}
