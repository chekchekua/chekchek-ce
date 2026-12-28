// Ctrl+P pressed while the document is being saved: the print waits for the
// answer of the server instead of being lost, prints the saved document once,
// and a refusal prints nothing.
import 'dart:async';
import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/print/print_actions.dart';
import 'package:oblik/core/providers.dart';
import 'package:oblik/core/routes.dart';
import 'package:oblik/core/rpc/rpc_exception.dart';

import '../../../harness_core/harness.dart';
import '../../../core/print/print_button_harness.dart';
import '../../../support/fake_rpc.dart';
import '../../../support/fixtures.dart';
import '../../../support/test_app.dart';

/// The answer of `doc.save`: the document of the request, saved.
JsonMap _savedDocument(JsonMap p) => {
  ...recalcInvoice(asJsonMap(p['doc'])),
  'id': invoiceId,
  'number': 'РН-000013',
  'version': 1,
  'status': p['post'] == true ? 'POSTED' : 'DRAFT',
};

/// A server whose `doc.save` answers when [saved] completes; an error of
/// [saved] is its refusal.
FakeRpc _rpc(Completer<void> saved) => standardRpc()
  ..onValue('meta.documentTypes', [
    for (final t in documentTypes)
      t['code'] == 'trade.sales_invoice'
          ? {
              ...t,
              'printForms': [
                {
                  'code': 'trade.sales_invoice',
                  'label': 'Видаткова накладна',
                  'default': true,
                },
              ],
            }
          : t,
  ])
  ..onValue('doc.new', invoiceJson(id: null))
  ..onValue('doc.get', invoiceJson(status: 'POSTED'))
  ..onValue('doc.list', page([]))
  ..onValue('doc.movements.get', movementsJson)
  ..onValue('links.get', relatedJson)
  ..on('doc.recalculate', (p) => recalcInvoice(asJsonMap(p['doc'])))
  ..on('doc.save', (p) async {
    await saved.future;
    return _savedDocument(p);
  })
  ..onValue('print.document', {
    'fileName': 'Видаткова накладна РН-000013.pdf',
    'contentType': 'application/pdf',
    'pages': 1,
    'base64': base64Encode(utf8.encode('%PDF-1.7 test')),
  });

Future<TestApp> _open(WidgetTester tester, FakeRpc rpc, String location) =>
    pumpApp(
      tester,
      rpc,
      location: location,
      overrides: [
        pdfOpenerProvider.overrideWith(
          (ref) => FilePdfOpener(
            api: ref.watch(apiProvider),
            writeFile: (name, bytes) async => '/print/$name',
            launch: (_) async => true,
          ),
        ),
      ],
    );

int _prints(FakeRpc rpc) =>
    rpc.calls.where((r) => r.method == 'print.document').length;

void main() {
  for (final (what, location, shift) in [
    ('a new document, «Провести»', '/documents/new/trade.sales_invoice', true),
    ('a saved document, «Провести»', AppRoutes.document(invoiceId), true),
    (
      'a saved document, «Провести і закрити»',
      AppRoutes.document(invoiceId),
      false,
    ),
  ]) {
    testWidgets('$what, then Ctrl+P at once: one print of the saved document', (
      tester,
    ) async {
      final saved = Completer<void>();
      final rpc = _rpc(saved);
      final app = await _open(tester, rpc, location);
      final form = app.documentForm;
      await form.field('counterparty').focus();
      await form.keys.chordNow([
        LogicalKeyboardKey.controlLeft,
        if (shift) LogicalKeyboardKey.shiftLeft,
      ], LogicalKeyboardKey.enter);
      await form.keys.chordNow([
        LogicalKeyboardKey.controlLeft,
      ], LogicalKeyboardKey.keyP);
      expect(_prints(rpc), 0);
      saved.complete();
      await app.screen.settle();
      expect(_prints(rpc), 1);
      expect(rpc.lastParams('print.document'), {'id': invoiceId});
    });
  }

  // The saved document has a page of its own, which opens for a few frames: a
  // key pressed in any of them prints too, from a field and from a table part.
  for (final table in [false, true]) {
    for (var frames = 0; frames < 8; frames++) {
      testWidgets('a new document from ${table ? 'a table part' : 'a field'}, '
          'Ctrl+P $frames frames after the answer: one print', (tester) async {
        final saved = Completer<void>();
        final rpc = _rpc(saved);
        final app = await _open(
          tester,
          rpc,
          '/documents/new/trade.sales_invoice',
        );
        final form = app.documentForm;
        if (table) {
          await form.table('goods').select(0, 'Кількість');
        } else {
          await form.field('counterparty').focus();
        }
        final keys = form.keys;
        await keys.chordNow([
          LogicalKeyboardKey.controlLeft,
          LogicalKeyboardKey.shiftLeft,
        ], LogicalKeyboardKey.enter);
        saved.complete();
        for (var i = 0; i < frames; i++) {
          await app.screen.pump(const Duration(milliseconds: 40));
        }
        await keys.chordNow([
          LogicalKeyboardKey.controlLeft,
        ], LogicalKeyboardKey.keyP);
        await app.screen.settle();
        expect(app.location, AppRoutes.document(invoiceId));
        expect(_prints(rpc), 1);
      });
    }
  }

  /// A new document whose posting was refused after Ctrl+P had been pressed;
  /// the server accepts the next save.
  Future<TestApp> refused(WidgetTester tester, FakeRpc rpc) async {
    final saved = Completer<void>();
    rpc.on('doc.save', (p) async {
      await saved.future;
      return null;
    });
    final app = await _open(tester, rpc, '/documents/new/trade.sales_invoice');
    final form = app.documentForm;
    await form.keys.chordNow([
      LogicalKeyboardKey.controlLeft,
      LogicalKeyboardKey.shiftLeft,
    ], LogicalKeyboardKey.enter);
    await form.keys.chordNow([
      LogicalKeyboardKey.controlLeft,
    ], LogicalKeyboardKey.keyP);
    saved.completeError(
      const RpcException(
        code: RpcErrorCode.businessRule,
        message: 'Недостатньо залишку',
      ),
    );
    await app.screen.settle();
    expect(form.errorNote.message, 'Недостатньо залишку');
    expect(_prints(rpc), 0);
    rpc.on('doc.save', _savedDocument);
    return app;
  }

  testWidgets('a refusal prints nothing, and the next save does not either', (
    tester,
  ) async {
    final rpc = _rpc(Completer<void>());
    final app = await refused(tester, rpc);
    await app.documentForm.keys.chordNow([
      LogicalKeyboardKey.controlLeft,
    ], LogicalKeyboardKey.keyS);
    await app.screen.settle();
    expect(app.location, AppRoutes.document(invoiceId));
    expect(_prints(rpc), 0);
  });

  testWidgets('after a refusal «Записати і друкувати» prints once', (
    tester,
  ) async {
    final rpc = _rpc(Completer<void>());
    final app = await refused(tester, rpc);
    await app.documentForm.keys.chordNow([
      LogicalKeyboardKey.controlLeft,
    ], LogicalKeyboardKey.keyP);
    await app.screen.settle();
    await app.screen.saveBeforePrintDialog.saveAndPrint();
    await app.screen.settle();
    expect(app.location, AppRoutes.document(invoiceId));
    expect(_prints(rpc), 1);
  });
}
