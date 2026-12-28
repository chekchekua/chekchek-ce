import 'dart:math' as math;

/// A beginning shorter than this is not worth cutting: it is a word or two.
const int sharedStartMin = 16;

/// The words a value of a column shares with another value at its start: how
/// much of [values] may be left out when a cell is too narrow, so that the part
/// that tells them apart is seen («Товариство з обмеженою відповідальністю
/// «Порцеляна Захід»» → «…«Порцеляна Захід»»). The length ends at the start of
/// a word; values without a shared beginning of [sharedStartMin] letters are
/// left out of the map.
Map<String, int> sharedStarts(Iterable<String> values) {
  final sorted = {
    for (final v in values)
      if (v.length > sharedStartMin) v,
  }.toList()..sort();
  final lengths = List.filled(sorted.length, 0);
  for (var i = 1; i < sorted.length; i++) {
    final common = _commonStart(sorted[i - 1], sorted[i]);
    lengths[i - 1] = math.max(lengths[i - 1], common);
    lengths[i] = math.max(lengths[i], common);
  }
  return {
    for (final (i, v) in sorted.indexed)
      if (wordStarts(v, lengths[i]).lastOrNull case final cut?
          when cut >= sharedStartMin)
        v: cut,
  };
}

int _commonStart(String a, String b) {
  final n = math.min(a.length, b.length);
  var i = 0;
  while (i < n && a.codeUnitAt(i) == b.codeUnitAt(i)) {
    i++;
  }
  return i;
}

/// The places in [text] up to [limit] where a word starts, after the first.
List<int> wordStarts(String text, int limit) => [
  for (var i = 1; i <= limit && i < text.length; i++)
    if (text[i - 1] == ' ' && text[i] != ' ') i,
];
