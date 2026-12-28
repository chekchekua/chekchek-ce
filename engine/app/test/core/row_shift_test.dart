// The paths a form keeps by the number of a row follow the row when the rows of
// the table part shift.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/row_shift.dart';

void main() {
  const paths = [
    'counterparty',
    'goods[0].item',
    'goods[1].drAnalytics.user.t1',
    'goods[2].qty',
    'services[1].qty',
    'goods',
  ];

  for (final (what, shift, rows) in [
    ('a new row between', RowShift.inserted('goods', 1), (['0'], ['2'], ['3'])),
    (
      'a new row at the end',
      RowShift.inserted('goods', 3),
      (['0'], ['1'], ['2']),
    ),
    (
      'a copy, unanswered as its source',
      RowShift.copied('goods', 1),
      (['0'], ['1', '2'], ['3']),
    ),
    ('a removed row', RowShift.removed('goods', 1), (['0'], <String>[], ['1'])),
    ('a row moved down', RowShift.moved('goods', 0, 2), (['2'], ['0'], ['1'])),
    ('a row moved up', RowShift.moved('goods', 2, 0), (['1'], ['2'], ['0'])),
    (
      'an answer that added a row above and removed the second',
      RowShift.matched('goods', [null, 0, 2]),
      (['1'], <String>[], ['2']),
    ),
  ]) {
    test(what, () {
      final (first, second, third) = rows;
      expect(shift.follow(paths), [
        'counterparty',
        for (final r in first) 'goods[$r].item',
        for (final r in second) 'goods[$r].drAnalytics.user.t1',
        for (final r in third) 'goods[$r].qty',
        'services[1].qty',
        'goods',
      ]);
    });
  }
}
