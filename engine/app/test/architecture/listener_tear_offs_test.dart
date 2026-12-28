// A listener is found again by equality (`removeListener`, `removeHandler`,
// `LeaveGuards.unregister`), and two tear-offs of a method of an extension are
// not equal. A listener declared in an extension (a part of a `State` split into
// files) is therefore never removed: it answers after the widget is gone. Such a
// method stays in the class.
import 'package:flutter_test/flutter_test.dart';

import 'source_scanner.dart';

/// What takes a listener back by equality.
final _takesBack = RegExp(
  r'\b(?:remove(?:Listener|StatusListener|Handler|GlobalRoute|Observer)'
  r'|unregister\w*)\(([^()]*)\)',
);

final _extension = RegExp(r'^extension\b[^{]*\{', multiLine: true);

/// The names of the methods declared in the extensions of [code].
Set<String> _extensionMethods(String code) => {
  for (final m in _extension.allMatches(code))
    for (final d in RegExp(
      r'^  (?! )[\w<>?,. ]+ (\w+)\(',
      multiLine: true,
    ).allMatches(code.substring(m.end, closingOf(code, m.end - 1))))
      d[1]!,
};

/// The listeners of [sources] (path to source, one library) that cannot be
/// removed.
List<String> lostListeners(Map<String, String> sources) {
  final code = {
    for (final MapEntry(:key, :value) in sources.entries)
      key: blankCommentsAndStrings(value),
  };
  final methods = {for (final c in code.values) ..._extensionMethods(c)};
  return [
    for (final MapEntry(key: path, value: c) in code.entries)
      for (final m in _takesBack.allMatches(c))
        for (final name in m[1]!.split(',').map((a) => a.trim()))
          if (methods.contains(name)) '$path:${lineOf(c, m.start)}: $name',
  ];
}

void main() {
  test('no listener is a tear-off of a method of an extension', () {
    final libraries = <String, Map<String, String>>{};
    for (final (path, src) in libSources()) {
      final head = RegExp(
        r"^part of '([^']+)';",
        multiLine: true,
      ).firstMatch(src)?.group(1);
      final library = head == null ? path : Uri.parse(path).resolve(head).path;
      (libraries[library] ??= {})[path] = src;
    }
    expect([for (final l in libraries.values) ...lostListeners(l)], isEmpty);
  });

  test('the rule sees a listener declared in another part', () {
    const page = '''
class _PageState extends State<Page> {
  void dispose() {
    focus.removeListener(_onFocus);
    focus.removeListener(_onScroll);
  }
  void _onScroll() {}
}
''';
    const part = '''
extension _PageFocus on _PageState {
  void _onFocus() {}
}
''';
    expect(lostListeners({'page.dart': page, 'part.dart': part}), [
      'page.dart:3: _onFocus',
    ]);
  });
}
