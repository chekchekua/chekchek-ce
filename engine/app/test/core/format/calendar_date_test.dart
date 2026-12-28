import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/format/calendar_date.dart';
import 'package:oblik/core/format/period.dart';

void main() {
  test('a date of the API is read and written back as it was', () {
    final d = CalendarDate.parse('2028-02-29');
    expect((d.year, d.month, d.day), (2028, 2, 29));
    expect('$d', '2028-02-29');
    expect(d.label, '29.02.2028');
    expect(d.period, Period(2028, 2));
    expect(d, CalendarDate.parse('2028-02-29'));
    expect(d.compareTo(CalendarDate.parse('2028-03-01')), isNegative);
  });

  test('what is no date is refused', () {
    for (final text in ['', '2026-02-29', '2026-13-01', '01.02.2026']) {
      expect(CalendarDate.tryParse(text), isNull, reason: text);
    }
    expect(() => CalendarDate.parse('2026-02-29'), throwsFormatException);
  });
}
