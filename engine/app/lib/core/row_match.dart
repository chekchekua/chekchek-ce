import 'dart:math' as math;
import 'dart:typed_data';

import 'json.dart';

/// For every row of [after], its place in [before], or `null` for a row that
/// was not there: which row is which once a table part came back from the
/// server.
///
/// Rows have no ids, and an answer may add or remove some in the middle (a
/// top-up to the minimum wage goes right below the pay of its employee). The
/// order of the rest is kept, so the rows are aligned in order: the pairing with
/// the most rows alike wins.
///
/// Two rows are never the same if the fill generated both for different things
/// (`rowOrigin.key`) or if they name different subjects: the first field of
/// [identity] that both fill (the employee, the item, the account). Of the
/// others, a row with the same values of the [identity] fields is the most alike,
/// and equal amounts only decide between such rows. A value that one side lacks
/// is not a different one: the server fills the dependent fields. One row changed
/// in its place is still that row, whatever has changed in it.
List<int?> matchRows(
  List<JsonMap> before,
  List<JsonMap> after, {
  required List<String> identity,
}) {
  final old = [for (final r in before) _Face.of(r, identity)];
  final now = [for (final r in after) _Face.of(r, identity)];
  final places = List<int?>.filled(now.length, null);

  final shorter = math.min(old.length, now.length);
  var head = 0;
  while (head < shorter && old[head].equals(now[head])) {
    places[head] = head;
    head++;
  }
  var tail = 0;
  while (tail < shorter - head &&
      old[old.length - 1 - tail].equals(now[now.length - 1 - tail])) {
    places[now.length - 1 - tail] = old.length - 1 - tail;
    tail++;
  }

  _align(
    old.sublist(head, old.length - tail),
    now.sublist(head, now.length - tail),
    (o, n) => places[head + n] = head + o,
  );
  return places;
}

/// The most cells of the table of [_align]. More rows than fit it all changed at
/// once (over two thousand) are compared only with those near their own place.
/// A table this full took about 200 ms on a desktop and 160 ms in JavaScript,
/// measured on a busy machine with 2500 rows all changed.
const _maxCells = 4000000;

/// Pairs [old] with [now] in order so that the likeness of the pairs
/// ([_Face.likeness]) is the greatest in sum; every pair goes to [same].
void _align(List<_Face> old, List<_Face> now, void Function(int, int) same) {
  final n = old.length;
  final m = now.length;
  if (n == 1 && m == 1) {
    if (!old.single.isOther(now.single)) same(0, 0);
    return;
  }
  if (n == 0 || m == 0) return;

  // old[i] is compared with now[i + low] … now[i + high] only: the shift of the
  // last row and `aside` rows more to each side.
  final shift = m - n;
  final aside = math.min(
    math.max(n, m),
    (_maxCells ~/ (n + 1) - shift.abs() - 1) ~/ 2,
  );
  if (aside < 1) return;
  final low = math.min(0, shift) - aside;
  final high = math.max(0, shift) + aside;
  final width = high - low + 1;

  // The weight of the best pairing of old[i…] with now[j…]; less than any for
  // the rows too far apart.
  final best = Float64List((n + 1) * width);
  double at(int i, int j) {
    final k = j - i - low;
    return k < 0 || k >= width ? -1 : best[i * width + k];
  }

  for (var i = n - 1; i >= 0; i--) {
    for (var j = math.min(m - 1, i + high); j >= math.max(0, i + low); j--) {
      final skip = math.max(at(i + 1, j), at(i, j + 1));
      final like = old[i].likeness(now[j]);
      best[i * width + j - i - low] = like == 0
          ? skip
          : math.max(skip, like + at(i + 1, j + 1));
    }
  }

  var i = 0;
  var j = 0;
  while (i < n && j < m) {
    final here = at(i, j);
    if (here == at(i + 1, j)) {
      i++;
    } else if (here == at(i, j + 1)) {
      j++;
    } else {
      same(i++, j++);
    }
  }
}

/// What of a row is compared: its key, the values that name it and the rest.
class _Face {
  _Face._(this.key, this.names, this.amounts);

  factory _Face.of(JsonMap row, List<String> identity) {
    final origin = row['rowOrigin'];
    final key = origin is Map ? origin['key']?.toString() : null;
    return _Face._(
      key,
      [for (final name in identity) _text(row[name])],
      {
        for (final MapEntry(:key, :value) in row.entries)
          // Not the name of a reference, which the server gives by itself.
          if (!identity.contains(key) &&
              key != 'rowOrigin' &&
              !key.endsWith(r'$'))
            key: ?_text(value),
      },
    );
  }

  /// The key of the generated row this one is or stands in for.
  final String? key;

  /// The values of the identity fields, in their order.
  final List<String?> names;
  final Map<String, String> amounts;

  /// A value as text, a number without the zeros of its scale («5» and
  /// «5.000» are equal); `null` for an empty one.
  static String? _text(Object? value) {
    if (value == null) return null;
    final text = '$value';
    if (text.isEmpty) return null;
    if (!_fraction.hasMatch(text)) return text;
    return text.replaceFirst(_zeros, '');
  }

  static final _fraction = RegExp(r'^-?\d+\.\d+$');
  static final _zeros = RegExp(r'\.?0+$');

  /// Whether [now] is certainly another row.
  bool isOther(_Face now) => key != null && now.key != null && key != now.key;

  /// The names of the two rows side by side: how many both fill, how many of
  /// those differ, whether the first of them (the subject) is the same, and how
  /// many only one of the rows fills.
  ({int both, int different, bool subject, int lacking}) _compared(_Face now) {
    var both = 0;
    var different = 0;
    var subject = true;
    var lacking = 0;
    for (var i = 0; i < names.length; i++) {
      final (a, b) = (names[i], now.names[i]);
      if (a == null || b == null) {
        if (a != b) lacking++;
        continue;
      }
      if (a != b) {
        different++;
        if (both == 0) subject = false;
      }
      both++;
    }
    return (
      both: both,
      different: different,
      subject: subject,
      lacking: lacking,
    );
  }

  /// The part of the amounts both rows have that are equal; 1 without any.
  double _equalAmounts(_Face now) {
    var both = 0;
    var equal = 0;
    for (final MapEntry(:key, :value) in amounts.entries) {
      final other = now.amounts[key];
      if (other == null) continue;
      both++;
      if (other == value) equal++;
    }
    return both == 0 ? 1 : equal / both;
  }

  /// Whether the names are the same and no amount that both rows have differs.
  bool equals(_Face now) {
    if (isOther(now)) return false;
    final (both: _, :different, subject: _, :lacking) = _compared(now);
    return different == 0 && lacking == 0 && _equalAmounts(now) == 1;
  }

  /// How much [now] is this row, 0 for another one. The most is for the same
  /// names; a name that one of the rows lacks weighs less than a different one,
  /// and equal amounts less than any name.
  double likeness(_Face now) {
    if (isOther(now)) return 0;
    final (:both, :different, :subject, :lacking) = _compared(now);
    if (!subject && (key == null || now.key == null)) return 0;
    final amounts = 0.01 * _equalAmounts(now);
    // A row still blank against one with names.
    if (both == 0 && lacking > 0) return 0.1 / lacking + amounts;
    final filled = 1 - 0.3 * lacking / math.max(1, names.length);
    if (different == 0) return filled + amounts;
    return 0.5 * filled * (1 - different / both) + amounts;
  }
}
