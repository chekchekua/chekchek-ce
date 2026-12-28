// The strip over the panel: what is remembered of it and the key that folds the
// panel.
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';

import '../../../../../harness_core/harness.dart';
import '../../../../../support/fixtures.dart';
import '../../../../../support/test_app.dart';
import '../document_panels_fixtures.dart';

void main() {
  testWidgets(
    'collapsed state and the last tab are remembered for the next document',
    (tester) async {
      final rpc = panelRpc();
      final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
      final panels = app.documentForm.panels;
      await panels.header.tabs.select('Товари на складах (1)');
      expect(app.screen, showsText('Вибуття'));
      expect(
        app.store.getString('ui.pref.docForm.panelTab.trade.sales_invoice'),
        jsonEncode('stock'),
      );

      await panels.header.toggle();
      expect(app.screen, hidesText('Вибуття'));
      expect(panels.header.tabs, isShown);
      final stored = jsonDecode(
        app.store.getString('ui.pref.split.docForm.bottom')!,
      ) as Map;
      expect(stored['c'], isTrue);

      // Another form of the same type opens collapsed, with the register tab
      // chosen.
      app.router.go('/documents');
      rpc.onValue('doc.list', page([]));
      await tester.pumpAndSettle();
      app.router.go('/documents/$invoiceId');
      await tester.pumpAndSettle();
      expect(app.screen, hidesText('Вибуття'));
      await app.documentForm.panels.header.toggle();
      expect(app.screen, showsText('Вибуття'));
    },
  );

  // The title bar has no button «Дт/Кт»: the tabs of the panel are always under
  // the form, and the key toggles it.
  testWidgets('no button «Дт/Кт»: Ctrl+Shift+D toggles the panel', (
    tester,
  ) async {
    final app = await pumpApp(
      tester,
      panelRpc(),
      location: '/documents/$invoiceId',
    );
    final form = app.documentForm;
    expect(form.page.actionLabels, isNot(contains('Дт/Кт')));
    expect(form.panels.glTable, isShown);
    // The first press moves the focus into the open panel, the second
    // collapses it.
    await form.togglePostings();
    await form.togglePostings();
    expect(form.panels.glTable, isNotShown);
    await form.togglePostings();
    expect(form.panels.glTable, isShown);
  });
}
