// Tests which row of a table part is which after an answer of the server that
// added, removed or recalculated rows.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/row_match.dart';

const _identity = ['employee', 'kind', 'division', 'month'];

JsonMap _pay(String employee, String kind, String amount, {String? key}) => {
  'employee': employee,
  'employee\$': 'Працівник $employee',
  'kind': kind,
  'division': 'D',
  'month': '2026-12',
  'amount': amount,
  if (key != null) 'rowOrigin': {'key': key, 'rule': 'fill', 'stamp': 'x'},
};

List<int?> _match(List<JsonMap> before, List<JsonMap> after) =>
    matchRows(before, after, identity: _identity);

void main() {
  final anna = _pay('A', 'SALARY', '4000');
  final bohdan = _pay('B', 'SALARY', '20000.00');
  final clara = _pay('C', 'SALARY', '20000.00');

  test('the same rows, with the names and the scale the server gives', () {
    final answered = [
      {...anna, 'amount': '4000.00', 'days': '22.000'},
      {...bohdan, r'kind$': 'Оклад'},
    ];
    expect(_match([anna, bohdan], answered), [0, 1]);
    expect(_match([], [anna]), [null]);
    expect(_match([anna], []), isEmpty);
  });

  test('a top-up below the changed pay, and the top-up gone', () {
    final topUp = _pay('A', 'TOP_UP', '4647');
    final changed = {...anna, 'amount': '9000'};
    expect(_match([anna, bohdan, clara], [anna, topUp, bohdan, clara]), [
      0,
      null,
      1,
      2,
    ]);
    expect(_match([changed, topUp, bohdan], [changed, bohdan]), [0, 2]);
    // The pay of everybody is recalculated in the same answer.
    expect(
      _match(
        [anna, topUp, bohdan, clara],
        [
          changed,
          {...bohdan, 'amount': '21000'},
          {...clara, 'amount': '21000'},
        ],
      ),
      [0, 2, 3],
    );
  });

  test('a top-up of one employee goes as that of the next one comes', () {
    final before = [anna, _pay('A', 'TOP_UP', '4647'), bohdan, clara];
    final after = [
      {...anna, 'amount': '9000'},
      {...bohdan, 'amount': '3000'},
      _pay('B', 'TOP_UP', '5647'),
      clara,
    ];
    expect(_match(before, after), [0, 2, null, 3]);
  });

  test('two rows with the same names differ by their amounts', () {
    final first = _pay('A', 'BONUS', '100');
    final second = _pay('A', 'BONUS', '200');
    final added = _pay('A', 'BONUS', '300');
    expect(_match([first, second], [first, added, second]), [0, null, 1]);
    expect(_match([first, second, added], [second, added]), [1, 2]);
  });

  test('a generated row is the row with its key', () {
    final before = [_pay('A', 'TOP_UP', '10', key: 'A|1')];
    expect(_match(before, [_pay('A', 'TOP_UP', '12', key: 'A|1')]), [0]);
    expect(_match(before, [_pay('A', 'TOP_UP', '10', key: 'A|2')]), [null]);
  });

  test('one row changed in its place stays that row', () {
    expect(_match([anna, bohdan], [anna, clara]), [0, 1]);
    expect(_match([<String, Object?>{}], [bohdan]), [0]);
  });

  test('a new row, blank or half filled, is not the one put above it', () {
    final topUp = _pay('A', 'TOP_UP', '4647');
    const blank = <String, Object?>{'month': '2026-12'};
    const begun = <String, Object?>{'employee': 'A', 'month': '2026-12'};
    for (final row in [const <String, Object?>{}, blank, begun]) {
      expect(_match([anna, row, bohdan], [anna, topUp, row, bohdan]), [
        0,
        null,
        1,
        2,
      ]);
    }
  });

  test('all rows changed at once keep their places', () {
    final before = [for (var i = 0; i < 600; i++) _pay('$i', 'SALARY', '1')];
    final after = [
      for (final r in before) {...r, 'amount': '2'},
    ];
    expect(_match(before, after), [for (var i = 0; i < 600; i++) i]);
  });

  test('so do thousands of them, with a row added and one removed', () {
    const count = 2500;
    final before = [for (var i = 0; i < count; i++) _pay('$i', 'SALARY', '1')];
    final after = [
      for (final r in before) {...r, 'amount': '2'},
    ];
    expect(_match(before, after), [for (var i = 0; i < count; i++) i]);

    final added = [after.first, _pay('0', 'TOP_UP', '3'), ...after.skip(1)];
    expect(_match(before, added), [0, null, for (var i = 1; i < count; i++) i]);
    expect(_match(before, [...after.skip(1)]), [
      for (var i = 1; i < count; i++) i,
    ]);
  });
}
