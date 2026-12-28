import 'package:intl/intl.dart';

import 'period.dart';

/// A calendar date `YYYY-MM-DD`, without a time and a time zone: what the API
/// calls `Date`. Like [Period], it is read once, where the answer is read, so a
/// text that is no date does not reach a screen.
class CalendarDate implements Comparable<CalendarDate> {
  const CalendarDate._(this.year, this.month, this.day);

  static final _wire = RegExp(r'^(\d{4})-(\d{2})-(\d{2})$');
  static final _shown = DateFormat('dd.MM.yyyy');

  static CalendarDate parse(String value) =>
      tryParse(value) ??
      (throw FormatException('Некоректна дата: «$value»', value));

  static CalendarDate? tryParse(String value) {
    final m = _wire.firstMatch(value);
    if (m == null) return null;
    final (y, mo, d) = (int.parse(m[1]!), int.parse(m[2]!), int.parse(m[3]!));
    final real = DateTime.utc(y, mo, d);
    if (real.year != y || real.month != mo || real.day != d) return null;
    return CalendarDate._(y, mo, d);
  }

  final int year;
  final int month;
  final int day;

  /// The month of the date.
  Period get period => Period(year, month);

  /// `31.12.2026`.
  String get label => _shown.format(DateTime(year, month, day));

  /// The form of the API: `2026-12-31`.
  @override
  String toString() =>
      '${year.toString().padLeft(4, '0')}-${month.toString().padLeft(2, '0')}'
      '-${day.toString().padLeft(2, '0')}';

  @override
  int compareTo(CalendarDate other) =>
      _ordinal(this).compareTo(_ordinal(other));

  static int _ordinal(CalendarDate d) => (d.year * 100 + d.month) * 100 + d.day;

  @override
  bool operator ==(Object other) =>
      other is CalendarDate &&
      other.year == year &&
      other.month == month &&
      other.day == day;

  @override
  int get hashCode => Object.hash(year, month, day);
}
