// «Дт/Кт» of a document: the columns the entries need, the drill-down of an
// account and the menu of an entry.

import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/format/formatters.dart';
import 'package:oblik/core/json.dart';

import '../../../../../harness_core/harness.dart';
import '../../../../../support/fixtures.dart';
import '../../../../../support/test_app.dart';
import '../document_panels_fixtures.dart';

void main() {
  testWidgets(
    'double click on an account opens its card for the month with subconto and its names',
    (tester) async {
      final rpc = panelRpc()..onValue('report.run', trialBalanceResult);
      final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
      final cell = app.documentForm.panels.gl.table.cell(0, 'Дт');
      expect(cell.text, '361');
      await cell.doubleTap();
      final uri = Uri.parse(app.location);
      expect(uri.path, '/reports/account_card');
      expect(uri.queryParameters, {
        'org': orgId,
        'from': '2026-03-01',
        'to': '2026-03-31',
        'account': '361',
        'sub1': alphaId,
        r'sub1$': 'ТОВ «Альфа»',
        'sub2': 'contract-5',
        r'sub2$': 'Договір № 5',
        'run': '1',
      });
    },
  );

  testWidgets('Enter on an entry offers the card, analysis and trial balance', (
    tester,
  ) async {
    final rpc = panelRpc()..onValue('report.run', trialBalanceResult);
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final panels = app.documentForm.panels;
    final content = panels.gl.table.cell(1, 'Зміст');
    expect(content.text, 'Собівартість');
    await content.tap();
    await panels.keys.enter();
    final menu = panels.gl.drillMenu;
    expect(menu.title, 'Проводка № 2: Дт 902 Кт 281');
    expect(app.screen, showsText('Проводка № 2: Дт 902 Кт 281'));
    expect(
      menu.labels,
      contains('Картка рахунку 281 (Стілець офісний / Основний склад)'),
    );
    expect(
      app.screen,
      showsText('Картка рахунку 281 (Стілець офісний / Основний склад)'),
    );
    await menu.choose('ОСВ за рахунком 281');
    final uri = Uri.parse(app.location);
    expect(uri.path, '/reports/trial_balance');
    expect(uri.queryParameters['account'], '281');
    expect(uri.queryParameters['bySubconto'], '1');
  });

  testWidgets('a currency entry shows its currency and amount before '
      'the hryvnias', (tester) async {
    final rpc = panelRpc()
      ..onValue('doc.movements.get', panelCurrencyMovements);
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final gl = app.documentForm.panels.gl.table;
    expect(gl.columns, [
      '№',
      'Дт',
      'Аналітика Дт',
      'Кт',
      'Аналітика Кт',
      'Валюта',
      'Сума у валюті',
      'Сума, грн',
      'Зміст',
      'Джерело',
    ]);
    expect(gl.cell(0, 'Валюта').text, 'USD');
    expect(gl.cell(0, 'Сума у валюті').text, Fmt.amount('100.00'));
    expect(gl.cell(0, 'Сума, грн').text, Fmt.amount('4150.00'));
    // The currency columns of a hryvnia entry are empty.
    expect(gl.cell(1, 'Валюта').text, '');
    expect(gl.cell(1, 'Сума у валюті').text, '');
    expect(gl.cell(1, 'Сума, грн').text, Fmt.amount('4200.00'));
  });

  testWidgets('the analytics R of a side follows its subconto: the cost '
      'object, then the dimensions; each on its line in the tooltip', (
    tester,
  ) async {
    final rpc = panelRpc()
      ..onValue('doc.movements.get', {
        'gl': [
          {
            'lineNo': 1,
            'source': 'primary',
            'sourceLabel': 'Документ',
            'date': '2026-03-20',
            'dr': '23',
            r'dr$': 'Виробництво',
            'drSub': ['item-dev'],
            r'drSub$': ['Розробка'],
            'cr': '631',
            r'cr$': 'Розрахунки з вітчизняними постачальниками',
            'crSub': [alphaId],
            r'crSub$': ['ТОВ «Альфа»'],
            'amount': '12000.00',
            'content': '',
            'drAnalytics': [
              {
                'analyticType': 'cost_object',
                r'analyticType$': 'Об\'єкт витрат',
                'value': 'obj-alpha',
                r'value$': 'Альфа: мобільний застосунок',
                'costObject': true,
              },
              {
                'analyticType': 'user.t1',
                r'analyticType$': 'Напрям бізнесу',
                'value': 'dir-mobile',
                r'value$': 'Мобільні',
                'costObject': false,
              },
            ],
          },
        ],
        'registers': <Object?>[],
      });
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final gl = app.documentForm.panels.gl.table;
    expect(
      gl.cell(0, 'Аналітика Дт').text,
      'Розробка · об\'єкт витрат «Альфа: мобільний застосунок» · '
      'Напрям бізнесу = Мобільні',
    );
    expect(gl.cell(0, 'Аналітика Кт').text, 'ТОВ «Альфа»');
  });

  testWidgets(
    'class 8: the analytics R of the function account stands with «Рахунок витрат» — the closing reads it there',
    (tester) async {
      final rpc = panelRpc()
        ..onValue('doc.movements.get', {
          'gl': [
            {
              'lineNo': 1,
              'source': 'primary',
              'sourceLabel': 'Документ',
              'date': '2026-01-31',
              'dr': '84',
              r'dr$': 'Інші операційні витрати',
              'drSub': <String>[],
              r'drSub$': <String>[],
              'cr': '441',
              r'cr$': 'Прибуток нерозподілений',
              'crSub': <String>[],
              r'crSub$': <String>[],
              'amount': '1000.00',
              'content': '',
              'origin': '92',
              r'origin$': 'Адміністративні витрати',
              'originAnalytics': [
                {
                  'analyticType': 'user.t1',
                  r'analyticType$': 'Проєкт',
                  'value': 'p1',
                  r'value$': 'Сонячна станція',
                  'costObject': false,
                },
              ],
            },
          ],
          'registers': <Object?>[],
        });
      final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
      final gl = app.documentForm.panels.gl.table;
      expect(
        gl.cell(0, 'Рахунок витрат').text,
        '92 · Проєкт = Сонячна станція',
      );
      expect(gl.cell(0, 'Аналітика Дт').text, '');
    },
  );

  testWidgets('class 8: «Рахунок витрат» shows the expense account by '
      'function of an entry on class 8', (tester) async {
    Map<String, Object?> entry(String dr, String? origin, String amount) => {
      'lineNo': 1,
      'source': 'primary',
      'sourceLabel': 'Документ',
      'date': '2026-10-31',
      'dr': dr,
      r'dr$': dr == '811'
          ? 'Виплати за окладами й тарифами'
          : 'Відрахування на загальнообов\'язкове державне соціальне '
                'страхування',
      'drSub': <String>[],
      r'drSub$': <String>[],
      'cr': dr == '811' ? '661' : '651',
      r'cr$': '',
      'crSub': <String>[],
      r'crSub$': <String>[],
      'amount': amount,
      'content': '',
      'origin': ?origin,
      if (origin != null)
        r'origin$': origin == '92' ? 'Адміністративні витрати' : 'Виробництво',
    };
    final rpc = panelRpc()
      ..onValue('doc.movements.get', {
        'gl': [
          entry('811', '92', '20000.00'),
          entry('811', '23', '15000.00'),
          entry('821', '92', '4400.00'),
        ],
        'registers': <Object?>[],
      });
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final gl = app.documentForm.panels.gl.table;
    expect(gl.columns, [
      '№',
      'Дт',
      'Аналітика Дт',
      'Рахунок витрат',
      'Кт',
      'Аналітика Кт',
      'Сума',
      'Зміст',
      'Джерело',
    ]);
    expect(gl.cell(0, 'Рахунок витрат').text, '92');
    expect(gl.cell(1, 'Рахунок витрат').text, '23');
    expect(gl.cell(2, 'Рахунок витрат').text, '92');
  });

  testWidgets('a phone: the collapsed card of an entry shows its amount', (
    tester,
  ) async {
    // The card of an entry must not read «1 · 361 · 702» with no amount on the
    // right. The entry of the cost has a quantity, so «Кількість» is the last
    // number of the table; being empty in the other entries, it is no amount
    // for the card.
    final withQty = <String, Object?>{
      ...panelMovements,
      'gl': [
        for (final g in panelMovements['gl']! as List)
          {...g as Map<String, Object?>, if (g['lineNo'] == 2) 'qty': '2.000'},
      ],
    };
    final app = await pumpApp(
      tester,
      panelRpc()..onValue('doc.movements.get', withQty),
      location: '/documents/$invoiceId',
      window: WindowSize.phone,
    );
    final gl = app.documentForm.panels.gl.table;
    await gl.ensureVisible();
    expect(gl.showsCards, isTrue);
    for (final (i, amount) in [(0, '1440.00'), (1, '300.00')]) {
      final card = gl.card(i);
      expect(card.places.amount, 'Сума');
      expect(card.amount, Fmt.amount(amount));
    }
  });

  testWidgets('an entry whose sides move different things shows both '
      'quantities with their units; the total does not add them up', (
    tester,
  ) async {
    JsonMap entry(int no, String part, JsonMap quantities) => {
      'lineNo': no,
      'source': 'inventory.costing',
      'sourceLabel': 'Собівартість запасів',
      'date': '2026-03-02',
      'dr': '281',
      'drSub': ['kit'],
      r'drSub$': ['Набір «Затишок»'],
      'cr': '281',
      'crSub': [part],
      r'crSub$': [part],
      'amount': '800.00',
      'content': '',
      ...quantities,
    };
    final rpc = panelRpc()
      ..onValue('doc.movements.get', {
        'gl': [
          entry(1, 'Кава', {
            'qty': '2.000',
            'qtyUnit': 'шт',
            'crQty': '4.000',
            'crQtyUnit': 'кг',
          }),
          entry(2, 'Чай', {'qty': '2.000'}),
        ],
        'glTotal': {'amount': '1600.00', 'qty': '4.000'},
        'registers': <Object?>[],
      });
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final gl = app.documentForm.panels.gl.table;
    expect(gl.cell(0, 'Кількість').text, 'Дт 2,000 шт / Кт 4,000 кг');
    expect(gl.cell(1, 'Кількість').text, '2,000');
    expect(app.documentForm.panels.gl.total, 'Разом: ${Fmt.amount('1600.00')}');
  });
}
