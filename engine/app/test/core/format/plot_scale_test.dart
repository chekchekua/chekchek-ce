import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/format/decimal.dart';
import 'package:oblik/core/format/plot_scale.dart';

void main() {
  Decimal d(String s) => Decimal.parse(s);
  List<String> ticks(List<String> values, {bool fromZero = true}) => [
    for (final t in PlotScale.of(values.map(d), fromZero: fromZero).ticks)
      t.normalize().toString(),
  ];

  test('the ticks are round and hold every value', () {
    expect(ticks(['840.00', '360.00']), [
      '0',
      '200',
      '400',
      '600',
      '800',
      '1000',
    ]);
    expect(ticks(['1200']), ['0', '500', '1000', '1500']);
    expect(ticks(['0.03']), ['0', '0.01', '0.02', '0.03']);
  });

  test('bars start from zero, a line does not have to', () {
    expect(ticks(['1010', '1050']).first, '0');
    expect(ticks(['1010', '1050'], fromZero: false), [
      '1010',
      '1020',
      '1030',
      '1040',
      '1050',
    ]);
  });

  test('a negative value goes to the other side of zero', () {
    expect(ticks(['-300', '100']), ['-300', '-200', '-100', '0', '100']);
    final scale = PlotScale.of([d('-300'), d('100')]);
    expect(scale.place(d('-300')), 0);
    expect(scale.place(Decimal.zero), 0.75);
    expect(scale.place(d('100')), 1);
  });

  test('one value and no values still have an axis', () {
    expect(ticks(['0']), ['0', '0.2', '0.4', '0.6', '0.8', '1']);
    expect(ticks([]), ticks(['0']));
    expect(ticks(['-50'], fromZero: false).last, '0');
  });
}
