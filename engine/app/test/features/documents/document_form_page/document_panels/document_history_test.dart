// Document history in the form: the versions with their authors, the hidden
// re-postings, comparing, restoring, the conflict dialog and the strip «Цей
// документ змінено: …».
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/rpc/rpc_client.dart';

import '../../../../harness_core/harness.dart';
import '../../../../support/fixtures.dart';
import '../../../../support/fixtures_auth.dart';
import '../../../../support/fixtures_history.dart';
import '../../../../support/test_app.dart';
import '../../../history/compare_dialog/compare_dialog_harness.dart';
import '../../../history/conflict_dialog/conflict_dialog_harness.dart';
import 'document_history_fixtures.dart';
import 'document_history_harness.dart';

/// Changes «Кількість» of the first goods row to 7 («7⏎» in one frame).
Future<void> _typeQty7(DocumentFormHarness form) async {
  final goods = form.table('goods');
  expect(goods.cell(0, 'Кількість').text, '2,000');
  await goods.select(0, 'Кількість');
  await form.keys.send(LogicalKeyboardKey.digit7);
  await form.keys.enter();
}

void main() {
  testWidgets('1005 opens the conflict dialog; «Порівняти» asks both '
      'diffs, «Повернутися» keeps the form, «Оновити» reloads it', (
    tester,
  ) async {
    final rpc = versionedRpc(version: 3)
      ..onError(
        'doc.save',
        RpcException(
          code: RpcErrorCode.conflict,
          message:
              'Поки ви редагували документ «Реалізація товарів і послуг '
              'РН-000012 від 15.03.2026», його змінено: Анна Коваль, 10:42 '
              '(версія 4, у вашій формі — 3). Ваші зміни ще не записано.',
          data: conflictData,
        ),
      );
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final form = app.documentForm;
    await _typeQty7(form);
    await form.save();

    final conflict = app.screen.conflictDialog;
    expect(conflict, isShown);
    expect(app.screen, showsText('Документ змінив інший користувач'));
    expect(conflict, showsTextContaining('змінено: Анна Коваль'));

    rpc.clearCalls();
    await conflict.compare();
    expect(app.screen, showsText('Що змінив(-ла) Анна Коваль'));
    expect(rpc.paramsOf('doc.version.diff').first, {
      'id': invoiceId,
      'from': 3,
      'to': 4,
    });
    final compare = app.screen.compareDialog;
    await compare.showMine();
    final mine = rpc.paramsOf('doc.version.diff').last;
    expect(mine['from'], 3);
    final goods = asJsonList(
      asJsonMap(asJsonMap(mine['doc'])['tables'])['goods'],
    );
    expect(asJsonMap(goods.single)['qty'], '7.000');
    expect(rpc.count('doc.version.diff'), 2);
    await compare.closeCompare();

    await conflict.back();
    expect(conflict, isNotShown);
    expect(app.screen, showsText('Реалізація товарів і послуг *'));

    await form.save();
    rpc
      ..clearCalls()
      ..onValue('doc.get', {...invoiceJson(status: 'POSTED'), 'version': 4});
    await app.screen.conflictDialog.reload();
    expect(rpc.count('doc.get'), 1);
    expect(app.screen, hidesText('Реалізація товарів і послуг *'));
  });

  testWidgets('a change by another user while the form is dirty shows '
      'who changed it, with «Порівняти» and «Оновити»', (tester) async {
    final rpc = versionedRpc(version: 3);
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final form = app.documentForm;
    await _typeQty7(form);

    rpc.onValue('doc.get', {...invoiceJson(status: 'POSTED'), 'version': 4});
    app.feed.push({
      'entity': 'DOCUMENT',
      'id': invoiceId,
      'action': 'SAVE',
      'by': {'userId': annaId, 'name': 'Анна Коваль'},
    });
    await tester.pumpAndSettle();
    expect(form.staleNote, isShown);
    expect(
      app.screen,
      showsTextContaining('Цей документ змінено: Анна Коваль'),
    );
    expect(form.staleCompareButton, isShown);

    await form.staleCompareButton.tap();
    expect(app.screen.conflictDialog, isShown);
    await app.screen.conflictDialog.back();
    expect(app.screen, showsText('Реалізація товарів і послуг *'));
  });
}
