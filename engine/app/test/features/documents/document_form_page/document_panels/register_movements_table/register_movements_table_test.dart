// The movements of a register: the names of codes, the order of the money
// columns, the drill-down of a dimension.

import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/format/formatters.dart';

import '../../../../../harness_core/harness.dart';
import '../../../../../support/fixtures.dart';
import '../../../../../support/test_app.dart';
import '../document_panels_fixtures.dart';

import 'package:oblik/features/documents/document_form_page/document_panels/register_movements_table/register_movements_table.dart';

void main() {
  // The account of `cash` is an item of any catalog (`refType`
  // «catalog»); Enter on its row opened «Сервер не містить довідника
  // «catalog»». The row names the catalog of its item (`account$type`).
  testWidgets('Enter on a money movement opens the card of its bank account', (
    tester,
  ) async {
    final rpc = panelRpc()
      ..onValue('doc.movements.get', panelCurrencyMovements);
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final panels = app.documentForm.panels;
    await panels.tabs.select('Грошові кошти (2)');
    await panels.register.table.cell(1, 'Рахунок / каса').tap();
    await panels.keys.enter();
    expect(app.location, '/catalogs/bank_account/acc-usd');
  });

  testWidgets('a money movement whose row does not name the catalog of its '
      'account opens nothing', (tester) async {
    final registers = panelCurrencyMovements['registers']! as List;
    final cash = Map<String, Object?>.from(registers.first as Map);
    cash['rows'] = [
      for (final r in cash['rows']! as List)
        Map<String, Object?>.from(r as Map)..remove(r'account$type'),
    ];
    final rpc = panelRpc()
      ..onValue('doc.movements.get', {
        'gl': panelCurrencyMovements['gl'],
        'registers': [cash],
      });
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final panels = app.documentForm.panels;
    await panels.tabs.select('Грошові кошти (2)');
    await panels.register.table.cell(1, 'Рахунок / каса').tap();
    await panels.keys.enter();
    expect(app.location, '/documents/$invoiceId');
  });

  test('a rate in basis points reads as a percent', () {
    expect(basisPointsText(2000), '20 %');
    expect(basisPointsText('700'), '7 %');
    expect(basisPointsText(1250), '12,5 %');
    expect(basisPointsText(0), '0 %');
  });

  // «Напрям OUT», «Подія NOT_OBJECT», «Ставка, б.п. 2000».
  testWidgets('register movements show the names of codes and the rate as '
      'a percent', (tester) async {
    final rpc = panelRpc()
      ..onValue('doc.movements.get', {
        'gl': panelMovements['gl'],
        'registers': [
          {
            'register': 'vat_events',
            'label': 'Події ПДВ',
            'dims': [
              {'name': 'direction', 'label': 'Напрям'},
              {'name': 'event', 'label': 'Подія'},
            ],
            'resources': [
              {'name': 'vatAmount', 'label': 'ПДВ', 'kind': 'AMOUNT'},
              {
                'name': 'rateBp',
                'label': 'Ставка ПДВ',
                'kind': 'INT',
                'basisPoints': true,
              },
            ],
            'rows': [
              {
                'date': '2026-03-15',
                'sign': 1,
                'direction': 'OUT',
                r'direction$': "Податкові зобов'язання (постачання)",
                'event': 'SHIPMENT',
                r'event$': 'Відвантаження',
                'vatAmount': '240.00',
                'rateBp': 2000,
              },
            ],
          },
        ],
      });
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    await app.documentForm.panels.tabs.select('Події ПДВ (1)');
    expect(app.screen, showsText("Податкові зобов'язання (постачання)"));
    expect(app.screen, showsText('Відвантаження'));
    expect(app.screen, showsText('20 %'));
    expect(app.screen, hidesText('OUT'));
    expect(app.screen, hidesText('2000'));
  });

  // «поміняй місцями стовбчики "сума грн" і "сума у валюті
  // рахунку"» — one rule for every table, by `currencyOf`.
  testWidgets('money movements read currency, amount in it, then hryvnias; '
      'a hryvnia row leaves the amount in the currency blank', (tester) async {
    final rpc = panelRpc()
      ..onValue('doc.movements.get', panelCurrencyMovements);
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final panels = app.documentForm.panels;

    await panels.tabs.select('Грошові кошти (2)');
    final cash = panels.register.table;
    expect(cash.columns, [
      'Дата',
      'Вид руху',
      'Вид',
      'Рахунок / каса',
      'Валюта',
      'Сума у валюті рахунку',
      'Сума, грн',
    ]);
    // The hryvnia account: the amount in the currency would repeat 4 200,00.
    expect(cash.cell(0, 'Валюта').text, 'UAH');
    expect(cash.cell(0, 'Сума у валюті рахунку').text, '');
    expect(cash.cell(0, 'Сума, грн').text, Fmt.amount('4200.00'));
    // The dollar account: 100,00 USD, that is 4 150,00 грн.
    expect(cash.cell(1, 'Валюта').text, 'USD');
    expect(cash.cell(1, 'Сума у валюті рахунку').text, Fmt.amount('100.00'));
    expect(cash.cell(1, 'Сума, грн').text, Fmt.amount('4150.00'));

    // The currency of a settlement is that of its contract.
    await panels.tabs.select('Розрахунки з контрагентами (2)');
    final settlements = panels.register.table;
    expect(settlements.columns, [
      'Дата',
      'Вид руху',
      'Контрагент',
      'Договір',
      'Валюта',
      'Сума у валюті',
      'Сума, грн',
      'ПДВ',
    ]);
    expect(settlements.cell(0, 'Валюта').text, '');
    expect(settlements.cell(0, 'Сума у валюті').text, '');
    expect(settlements.cell(0, 'Сума, грн').text, Fmt.amount('1440.00'));
    expect(settlements.cell(1, 'Валюта').text, 'USD');
    expect(settlements.cell(1, 'Сума у валюті').text, Fmt.amount('100.00'));
  });

  testWidgets('a phone: the card of a movement shows the amount in hryvnias, '
      'not the last number of the register', (tester) async {
    // In the other tabs of the panel too, the last number is not the amount:
    // the last resource of «Розрахунки з контрагентами» is «ПДВ», of «Грошові
    // кошти» it is «Сума у валюті рахунку».
    final app = await pumpApp(
      tester,
      panelRpc()..onValue('doc.movements.get', panelCurrencyMovements),
      location: '/documents/$invoiceId',
      window: WindowSize.phone,
    );
    final panels = app.documentForm.panels;
    for (final register in ['settlements', 'cash']) {
      await panels.showRegister(register);
      final table = panels.register.table;
      await table.ensureVisible();
      expect(table.showsCards, isTrue);
      expect(table.card(0).places.amount, 'Сума, грн', reason: register);
    }
    expect(panels.register.table.card(1).amount, Fmt.amount('4150.00'));
  });
}
