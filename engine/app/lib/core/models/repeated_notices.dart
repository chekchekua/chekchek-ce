/// The rule that says one cause once, for every list of messages of the server
/// (the warnings of a document, the notices of a report, the diagnostics of the
/// closing): messages of one code that differ only in whom they are about
/// («Бойко І. П.: не вказано…», «Коваль А. С.: не вказано…») are one message
/// with the list of them; a message repeated word for word is said once with the
/// number of times.
library;

/// How many of those a message is about are named before the list is unfolded.
const namedSubjects = 3;

/// One cause: the messages that say it.
class RepeatedNotices<T> {
  const RepeatedNotices(this.items, this.message, this.subjects);

  /// The messages of the server, in its order; never empty.
  final List<T> items;

  /// What happened, said once.
  final String message;

  /// Whom or what it is about, each once; empty if the message is the whole
  /// text of the server.
  final List<String> subjects;

  T get first => items.first;

  /// Whether the short list ([subjectsLine]) leaves somebody out.
  bool get folds => subjects.length > namedSubjects;

  /// «Стосується 8: Бойко І. П., Коваль А. С., Лис О. В. і ще 5», or everybody
  /// if [all]; `null` without [subjects].
  String? subjectsLine({bool all = false}) {
    if (subjects.isEmpty) return null;
    final n = subjects.length;
    if (all || !folds) return 'Стосується $n: ${subjects.join('; ')}';
    return 'Стосується $n: ${subjects.take(namedSubjects).join('; ')} '
        'і ще ${n - namedSubjects}';
  }
}

/// [items] by cause, in the order in which each cause first appears. [text] is
/// the message, [code] its code in the catalogue of notices, and [rest] what
/// else must be the same for one cause (the severity, why, what to do).
List<RepeatedNotices<T>> repeatedNotices<T>(
  Iterable<T> items, {
  required String Function(T) text,
  required String? Function(T) code,
  required Object? Function(T) rest,
}) {
  final byText = <(String?, String, Object?), List<T>>{};
  for (final i in items) {
    // What is said of somebody is the same cause; a message without a code (an
    // older server) is compared whole.
    final c = code(i);
    final said = c == null || c.isEmpty ? text(i) : _split(text(i)).said;
    byText.putIfAbsent((c, said, rest(i)), () => []).add(i);
  }
  return [for (final group in byText.values) _of(group, text)];
}

RepeatedNotices<T> _of<T>(List<T> items, String Function(T) text) {
  final whole = {for (final i in items) text(i)};
  if (whole.length == 1) {
    final n = items.length;
    return RepeatedNotices(
      items,
      n == 1 ? whole.single : '${whole.single} (×$n)',
      const [],
    );
  }
  final said = _split(whole.first).said;
  return RepeatedNotices(
    items,
    '${said[0].toUpperCase()}${said.substring(1)}',
    [for (final t in whole) _split(t).subject],
  );
}

/// «Бойко І. П.: не вказано…» is said of «Бойко І. П.»; a message without a
/// subject is all said.
({String subject, String said}) _split(String message) {
  final at = message.indexOf(': ');
  final said = at <= 0 ? '' : message.substring(at + 2).trim();
  return said.isEmpty
      ? (subject: '', said: message)
      : (subject: message.substring(0, at).trim(), said: said);
}
