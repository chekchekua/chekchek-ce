import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/ui/temp_folder_io.dart';
import 'package:oblik/features/reports/print_service_io.dart';

// Desktop: a printout holds accounting data (names, tax codes, sums), so other
// users of the computer cannot read it.
void main() {
  test('a printout is in the folder open to its owner alone', () async {
    final launched = <String>[];
    Future<bool> launch(String path) async {
      launched.add(path);
      return true;
    }

    await printHtml('<p>перша</p>', launch: launch);
    await printHtml('<p>друга</p>', launch: launch);
    final folder = await privateTempFolder('print');
    addTearDown(() => folder.deleteSync(recursive: true));
    for (final path in launched) {
      expect(File(path).parent.parent.path, folder.path);
    }
    if (!Platform.isWindows) {
      expect(folder.statSync().mode & 0x3f, 0, reason: 'group and others');
    }
    expect(
      [for (final path in launched) File(path).readAsStringSync()],
      ['<p>перша</p>', '<p>друга</p>'],
      reason: 'the second printout leaves the first in place',
    );
  });
}
