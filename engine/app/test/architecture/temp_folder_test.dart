// The temporary folder of the system is open to every user of the computer, and
// the files of the client hold accounting data. So one file asks for that
// folder, `core/ui/temp_folder_io.dart`, and closes it to others; everything
// else writes into its `privateTempFolder`.
import 'package:flutter_test/flutter_test.dart';

import 'source_scanner.dart';

const _owner = 'lib/core/ui/temp_folder_io.dart';

void main() {
  test('only privateTempFolder uses the shared temporary folder', () {
    final found = <String>[];
    var owner = false;
    for (final (path, src) in libSources()) {
      final code = blankCommentsAndStrings(src);
      for (final m in RegExp(r'\bsystemTemp\b').allMatches(code)) {
        if (path.endsWith(_owner)) {
          owner = true;
        } else {
          found.add('$path:${lineOf(code, m.start)}');
        }
      }
    }
    expect(owner, isTrue, reason: '$_owner asks for the folder');
    expect(found, isEmpty, reason: 'use privateTempFolder ($_owner)');
  });
}
