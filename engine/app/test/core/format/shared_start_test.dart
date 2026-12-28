// The beginning values of a column share is left out before the part that
// tells them apart.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/format/shared_start.dart';

void main() {
  test('the legal form shared by the names is cut at a word', () {
    const west = 'Товариство з обмеженою відповідальністю «Порцеляна Захід»';
    const east = 'Товариство з обмеженою відповідальністю «Порцеляна Схід»';
    const other = 'Приватне підприємство «Кварц»';
    final starts = sharedStarts([west, east, other, west]);
    expect(west.substring(starts[west]!), 'Захід»');
    expect(east.substring(starts[east]!), 'Схід»');
    expect(starts.containsKey(other), isFalse);
  });

  test('short and equal values share nothing', () {
    expect(sharedStarts(['Склад 1', 'Склад 2']), isEmpty);
    expect(
      sharedStarts(List.filled(3, 'Основний склад підприємства')),
      isEmpty,
    );
  });

  test('the starts of the words', () {
    expect(wordStarts('аб вг де', 5), [3]);
    expect(wordStarts('аб вг де', 8), [3, 6]);
  });
}
