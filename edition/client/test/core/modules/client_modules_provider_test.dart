import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/modules/active_modules.dart';
import 'package:oblik_vat/features/vat/vat_module.dart';
import 'package:oblik_community/modules.dart';

import '../../../../../engine/app/test/support/fixtures.dart';
import '../../../../../engine/app/test/support/test_app.dart';

/// The test app holds the client modules of `lib/modules.dart`, as `main.dart`
/// passes them; a test of a build without some modules passes its own list (the
/// tests that check a missing addition).
void main() {
  testWidgets('the app holds every client module by default', (tester) async {
    final app = await pumpApp(tester, standardRpc());
    expect(app.container.read(clientModulesProvider), clientModules);
    expect(app.container.read(activeModulesProvider).modules, clientModules);
  });

  testWidgets('a test gives the modules of its build', (tester) async {
    final app = await pumpApp(tester, standardRpc(), modules: [vatModule]);
    expect(app.container.read(activeModulesProvider).modules, [vatModule]);
  });
}
