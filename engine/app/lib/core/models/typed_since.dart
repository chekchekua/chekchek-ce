import 'dart:convert';

import '../json.dart';

/// [answer] with the values that were typed while the server was preparing it:
/// those of [now] that differ from the [sent] ones. A form stays open for input
/// during a call, and its answer never erases what the user typed meanwhile.
///
/// The values of a form are keyed by field, a table part by its name (its rows
/// are one value). The names of the references (`<field>$`, also those of the
/// values of a block: `<field>.….$`) go with their values. [typed] are the keys
/// whose values were kept.
({JsonMap values, Set<String> typed}) typedSince(
  JsonMap answer, {
  required JsonMap sent,
  required JsonMap now,
}) {
  bool isName(String key) => key.endsWith(r'$');
  final typed = {
    for (final key in {...sent.keys, ...now.keys})
      if (!isName(key) &&
          !sameJson(sent[key], now[key]) &&
          !sameJson(answer[key], now[key]))
        key,
  };
  if (typed.isEmpty) return (values: answer, typed: typed);
  bool kept(String key) =>
      typed.contains(key) ||
      isName(key) && typed.any((t) => key == '$t\$' || key.startsWith('$t.'));
  return (
    values: {
      for (final e in answer.entries)
        if (!kept(e.key)) e.key: e.value,
      for (final e in now.entries)
        if (kept(e.key)) e.key: e.value,
    },
    typed: typed,
  );
}

/// Whether two values of a form are the same in JSON.
bool sameJson(Object? a, Object? b) => jsonEncode(a) == jsonEncode(b);
