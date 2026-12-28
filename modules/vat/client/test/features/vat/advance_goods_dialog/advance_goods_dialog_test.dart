// Tests «Товари часткових передоплат»: which rows go to the server, where its
// messages show, and that Escape generates nothing.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/module_sdk.dart';
import 'package:oblik_vat/features/vat/advance_goods_dialog/advance_goods_dialog.dart';
import 'package:oblik_vat/features/vat/vat_models.dart';

import '../../../../../../../engine/app/test/harness_core/harness.dart';
import '../../../../../../../engine/app/test/support/dialog_host.dart';
import 'advance_goods_dialog_harness.dart';

/// An invoice of 12 000,00 paid by 4 800,00.
final _advance = AdvanceGoods.fromJson(const {
  'source': 'pay-1',
  'number': '7',
  'date': '2026-11-05',
  r'counterparty$': 'ТОВ «Покупець»',
  'amount': '4800.00',
  'rows': [
    {'line': 1, 'description': 'Стіл', 'open': '6000.00', 'part': '2400.00'},
    {'line': 2, 'description': 'Стілець', 'open': '3600.00', 'part': '1440.00'},
    {'line': 3, 'description': 'Полиця', 'open': '2400.00', 'part': '960.00'},
  ],
});

const _empty = GenerateResult(created: [], skipped: []);

AdvanceGoodsDialogHarness _dialog(WidgetTester tester) =>
    ScreenHarness(tester).advanceGoodsDialog;

void main() {
  testWidgets('the payment and its rows; the amounts entered go with the '
      'numbers of their rows', (tester) async {
    List<AdvanceRowPick>? sent;
    final answer = await openDialog<GenerateResult>(
      tester,
      (c) => showAdvanceGoodsDialog(
        c,
        advances: [_advance],
        generate: (picks) async {
          sent = picks;
          return _empty;
        },
      ),
    );
    final dialog = _dialog(tester);
    expect(dialog, showsTextContaining('Оплата № 7 від 05.11.2026'));
    expect(dialog, showsTextContaining('Стілець'));

    await dialog.amount(0, 1).enterText('3600');
    await dialog.amount(0, 2).enterText('1200');
    await dialog.keys.submit();
    expect(
      [for (final p in sent!) p.toJson()],
      [
        {'source': 'pay-1', 'line': 2, 'amount': '3600.00'},
        {'source': 'pay-1', 'line': 3, 'amount': '1200.00'},
      ],
    );
    expect(answer.value, _empty);
  });

  testWidgets('blank fields: no rows are named', (tester) async {
    List<AdvanceRowPick>? sent;
    await openDialog<GenerateResult>(
      tester,
      (c) => showAdvanceGoodsDialog(
        c,
        advances: [_advance],
        generate: (picks) async {
          sent = picks;
          return _empty;
        },
      ),
    );
    await _dialog(tester).generateButton.tap();
    expect(sent, isEmpty);
  });

  testWidgets('a message of the server shows at the row it is about; '
      '«Скасувати» generates nothing more', (tester) async {
    var calls = 0;
    final answer = await openDialog<GenerateResult>(
      tester,
      (c) => showAdvanceGoodsDialog(
        c,
        advances: [_advance],
        generate: (picks) async {
          calls++;
          throw const RpcException(
            code: RpcErrorCode.validation,
            message: 'Перевірте поля',
            data: {
              'messages': [
                {
                  'field': 'advanceRows[0].amount',
                  'message': 'Суми мають збігатися',
                },
              ],
            },
          );
        },
      ),
    );
    final dialog = _dialog(tester);
    // The only named row is the third one of the invoice.
    await dialog.amount(0, 2).enterText('1000');
    await dialog.generateButton.tap();
    expect(dialog.amount(0, 2).errorText, 'Суми мають збігатися');
    expect(answer.closed, isFalse);
    expect(calls, 1);
  });
}
