// One rule for the search of every screen (`DsSearchHost`): Ctrl+F and a letter
// typed in the list lead into it. A field with a `focusNode` of its own opts
// out, so its screen must lead the keys itself: it wraps the list in
// `DsFindScope` or starts the typing with `TypedIntoField`.
import 'package:flutter_test/flutter_test.dart';

import 'source_scanner.dart';

final _field = RegExp(r'\bDsSearchField\(');
final _leads = RegExp(r'\b(DsFindScope\(|TypedIntoField\.begin\()');

/// The arguments of the call that opens at [open].
String _arguments(String code, int open) {
  var depth = 0;
  for (var i = open; i < code.length; i++) {
    if (code[i] == '(') depth++;
    if (code[i] == ')' && --depth == 0) return code.substring(open, i);
  }
  return code.substring(open);
}

/// The search fields of [src] with a focus of their own that nothing leads to.
List<int> _unled(String src) {
  final code = blankCommentsAndStrings(src);
  if (_leads.hasMatch(code)) return const [];
  return [
    for (final m in _field.allMatches(code))
      if (_arguments(code, m.end - 1).contains('focusNode:') &&
          !_arguments(code, m.end - 1).contains('this.focusNode'))
        lineOf(code, m.start),
  ];
}

/// Fields whose keys are led by the widget that builds them.
const _ledFromOutside = {
  // The page of the section (`section_page.dart`).
  'features/sections/section_page/section_search/section_search.dart',
  // The help page (`help_reader_find.dart`).
  'features/help/help_page/help_find_bar/help_find_bar.dart',
};

void main() {
  test('a search field with its own focus is led to by its screen', () {
    final found = [
      for (final (path, src) in libSources())
        if (!_ledFromOutside.any(path.endsWith))
          for (final line in _unled(src)) '$path:$line',
    ];
    expect(
      found,
      isEmpty,
      reason:
          'Ctrl+F і набір літер не ведуть у пошук: приберіть focusNode '
          '(клавіші веде DsSearchHost) або покладіть список у DsFindScope\n'
          '${found.join('\n')}',
    );
  });

  test('the scanner', () {
    expect(_unled('DsSearchField(focusNode: a)'), [1]);
    expect(_unled('DsSearchField(controller: a)'), isEmpty);
    expect(_unled('DsFindScope(child: DsSearchField(focusNode: a))'), isEmpty);
  });
}
