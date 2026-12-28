// The postings panel is always at the bottom of a document form: open by
// default, on a draggable divider, with the account names, subconto, «Разом»
// and the drill-down to the account card.
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/format/formatters.dart';
import 'package:oblik/core/ui_prefs.dart';
import 'package:oblik/features/documents/document_form_page/document_form_page.dart';

import '../../../../harness_core/harness.dart';
import '../../../../support/fixtures.dart';
import '../../../../support/test_app.dart';
import 'document_panels_fixtures.dart';

void main() {
  testWidgets(
    'a posted document opens with its entries at the bottom, names and total',
    (tester) async {
      final rpc = panelRpc();
      final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
      final panels = app.documentForm.panels;

      expect(rpc.count('doc.movements.get'), 1);
      expect(panels.tabs, isShown);
      expect(app.screen, showsText('Дт/Кт (2)'));
      expect(app.screen, showsText('Товари на складах (1)'));
      expect(panels.summary, 'Проводок: 2 · Сума: ${Fmt.amount('1740.00')}');
      final gl = panels.glTable;
      expect(gl, showsText('ТОВ «Альфа» / Договір № 5'));
      // «Джерело» is the server's sourceLabel, not the code of the source.
      expect(gl, showsText('Документ'));
      expect(gl, showsText('Собівартість списання'));
      expect(gl, hidesText('inventory.costing'));
      expect(
        app.screen,
        showsTooltip(
          '361 Розрахунки з вітчизняними покупцями\n'
          'Подвійне клацання — картка рахунку',
        ),
      );
      expect(panels.glTotal, 'Разом: ${Fmt.amount('1740.00')}');
      // No entry has a quantity or a currency amount, so there are no such
      // columns.
      expect(gl, hidesText('Кількість'));
      expect(gl, hidesText('Вал. сума'));
    },
  );

  testWidgets('a draft says it is not posted; posting shows the entries', (
    tester,
  ) async {
    final rpc = panelRpc(status: 'DRAFT');
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final panels = app.documentForm.panels;
    expect(panels.note('not-posted'), isShown);
    expect(rpc.count('doc.movements.get'), 0);

    await panels.postButton.tap();
    expect(rpc.lastParams('doc.save')['post'], isTrue);
    // revision++ after posting reloads the panel without reopening the form.
    expect(rpc.count('doc.movements.get'), 1);
    expect(panels.glTable, isShown);
    expect(app.screen, showsText('Дт/Кт (2)'));
  });

  testWidgets('a new document explains when the entries appear', (
    tester,
  ) async {
    final rpc = panelRpc()..onValue('doc.new', invoiceJson(id: null));
    final app = await pumpApp(
      tester,
      rpc,
      location: '/documents/new/trade.sales_invoice',
    );
    expect(app.documentForm.panels.note('new'), isShown);
    expect(rpc.count('doc.movements.get'), 0);
  });

  testWidgets('Ctrl+Shift+D opens a collapsed panel; Esc goes back', (
    tester,
  ) async {
    final rpc = panelRpc();
    final app = await pumpApp(
      tester,
      rpc,
      location: '/documents/$invoiceId',
      store: {
        'session.period': '2026-03',
        'ui.pref.split.docForm.bottom': jsonEncode({'f': 0.3, 'c': true}),
      },
    );
    final form = app.documentForm;
    expect(form.panels.glTable, isNotShown);
    await form.togglePostings();
    expect(form.panels.glTable, isShown);

    // Esc inside the panel returns to the document instead of closing it.
    await form.keys.escape();
    expect(app.location, '/documents/$invoiceId');
    expect(app.screen, hidesText('Закрити документ?'));
  });

  testWidgets(
    'Ctrl+Shift+D follows a collapsed state restored from the base after start',
    (tester) async {
      final app = await pumpApp(
        tester,
        panelRpc(),
        location: '/documents/$invoiceId',
      );
      final form = app.documentForm;
      expect(form.panels.glTable, isShown);
      // The shell applies `ui.prefs.get` of the database after the form is
      // built (a reload of the page), and the panel collapses.
      ProviderScope.containerOf(
        app.screen.first(WidgetHarness.ofType<Scaffold>()).element,
      ).read(layoutPrefsProvider.notifier).restore({
        'split.docForm.bottom': {'f': 0.3, 'c': true},
      });
      await tester.pumpAndSettle();
      expect(form.panels.glTable, isNotShown);

      await form.togglePostings();
      expect(form.panels.glTable, isShown);
    },
  );

  testWidgets('a document without postings has a low panel of its own', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(1280, 700);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final rpc = panelRpc()..onValue('doc.new', invoiceJson(id: null));
    var app = await pumpApp(
      tester,
      rpc,
      location: '/documents/new/trade.sales_invoice',
    );
    expect(app.documentForm.split.id, docFormDraftSplitId);
    final draftPanel = app.documentForm.panels.height;

    app = await pumpApp(tester, panelRpc(), location: '/documents/$invoiceId');
    expect(app.documentForm.split.id, docFormSplitId);
    expect(app.documentForm.panels.height, greaterThan(draftPanel));
  });

  testWidgets('unsaved changes of a posted document are flagged in the panel', (
    tester,
  ) async {
    final app = await pumpApp(
      tester,
      panelRpc(),
      location: '/documents/$invoiceId',
    );
    final form = app.documentForm;
    expect(form.panels.note('stale'), isNotShown);
    await form.comment.enterText('Уточнення');
    expect(form.panels.note('stale'), isShown);
  });
}
