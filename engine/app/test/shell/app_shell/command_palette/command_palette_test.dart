// The command palette finds the declarations of «Регламентована звітність».
import 'package:flutter_test/flutter_test.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fixtures.dart';
import '../../../support/test_app.dart';

void main() {
  testWidgets('a declaration is found by a word of its name and by the code of '
      'its form, and opens its tab; one the organization does not file is not '
      'offered', (tester) async {
    final rpc = standardRpc()..on('regforms.form.list', (_) => filedForms);
    final app = await pumpApp(tester, rpc);
    var palette = await app.shell.openPalette();
    await palette.search('Декларація з акц');
    expect(
      palette.entries.first,
      contains('Звітність: Декларація з акцизного податку'),
    );

    await palette.search('J2104505');
    expect(palette.entries.where((e) => e.contains('транспортного')), isEmpty);

    await palette.search('J0209514');
    expect(
      palette.entries.first,
      contains('Звітність: Декларація з акцизного податку'),
    );
    await palette.runSelected();
    expect(app.location, '/regforms?module=retail');

    // The VAT return is offered once.
    palette = await app.shell.openPalette();
    await palette.search('J0200126');
    expect(palette.entries.where((e) => e.contains('ПДВ')), hasLength(1));
  });
}
