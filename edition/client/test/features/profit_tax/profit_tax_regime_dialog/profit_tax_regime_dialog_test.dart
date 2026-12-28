import 'package:flutter_test/flutter_test.dart';
import 'package:oblik_closing/features/profit_tax/profit_tax_regime_dialog/profit_tax_regime_dialog.dart';

import '../../../../../../engine/app/test/harness_core/harness.dart';
import '../../../../../../engine/app/test/support/fixtures.dart';
import '../../../../../../engine/app/test/support/permits.dart';
import '../../../../../../engine/app/test/support/test_app.dart';
import '../../../../../../engine/app/test/features/closing/closing_fixtures.dart';
import '../../closing/closing_page/closing_page_harness.dart';

/// `profitTax.regime.get` of a new enterprise: no income of 2025 in the
/// program, the policy chose the year and no differences.
Map<String, Object?> _regime({
  String? income,
  String source = 'NONE',
  bool over = false,
}) => {
  'org': orgId,
  'year': 2026,
  'priorYearIncome': income,
  'incomeSource': source,
  'entered': source == 'ENTERED' ? income : null,
  'limit': '40000000.00',
  'overLimit': over,
  'policyPeriod': 'YEAR',
  'policyDifferences': false,
  'period': over ? 'QUARTER' : 'YEAR',
  'applyDifferences': over,
  'overrides': [
    if (over)
      'Дохід 2025 року перевищує 40 000 000,00 грн: декларація щокварталу і '
          'різниці обов\'язкові (ПКУ пп. 134.1.1, п. 137.5)',
  ],
};

Map<String, Object?> _loss({String opening = '0.00', String? entered}) => {
  'org': orgId,
  'year': 2026,
  'opening': opening,
  'source': entered == null ? 'NONE' : 'OPENING',
  'editable': true,
  'entered': entered,
  'largeTaxpayer': false,
  'deducted': '0.00',
  'carriedForward': null,
};

Map<String, Object?> _other({
  bool applies = false,
  String asset = '0.00',
  String liability = '0.00',
  String note = '',
  int? enteredYear,
  bool editable = true,
}) => {
  'org': orgId,
  'year': 2026,
  'applies': applies,
  'asset': asset,
  'liability': liability,
  'note': note,
  'enteredYear': enteredYear,
  'editable': editable,
};

void main() {
  test('amounts typed with spaces and a comma', () {
    expect(parseAmountInput('41 250 000,5'), '41250000.50');
    expect(parseAmountInput('120000'), '120000.00');
    expect(parseAmountInput('-5'), isNull);
    expect(parseAmountInput('-360,00', signed: true), '-360.00');
    expect(parseAmountInput('−1 332', signed: true), '-1332.00');
    expect(parseAmountInput('12,345'), isNull);
    expect(parseAmountInput(''), isNull);
  });

  testWidgets('«Закриття»: the income of 2025 and the loss on 01.01.2026 are '
      'entered for an enterprise without the previous year in the program', (
    tester,
  ) async {
    final rpc = closingRpc()
      ..onValue('profitTax.regime.get', _regime())
      ..onValue('profitTax.taxLoss.get', _loss())
      ..onValue('profitTax.otherDifferences.get', _other())
      // The commands answer what they wrote; the dialog reads the state again.
      ..onValue('profitTax.priorYearIncome.set', {
        'org': orgId,
        'year': 2026,
        'entered': '41250000.00',
      })
      ..onValue('profitTax.taxLoss.set', {
        'org': orgId,
        'year': 2026,
        'entered': '120000.00',
      });
    final app = await pumpApp(tester, rpc, location: '/closing');
    final dialog = await app
        .harness(ClosingPageHarness.kind)
        .openProfitTaxRegime();
    expect(rpc.lastParams('profitTax.regime.get'), {
      'org': orgId,
      'year': 2026,
    });
    expect(
      app.screen,
      showsText(
        'Дохід 2025 року: — (не введено; нове підприємство його не має)',
      ),
    );
    expect(
      dialog.income.value,
      'Дохід 2025 року: — (не введено; нове підприємство його не має)',
    );
    expect(app.screen, showsText('Звітний період 2026: рік'));
    expect(dialog.period.value, 'Звітний період 2026: рік');

    // 41 250 000,00 > 40 000 000,00: quarters and differences by law.
    rpc
      ..onValue(
        'profitTax.regime.get',
        _regime(income: '41250000.00', source: 'ENTERED', over: true),
      )
      ..onValue('profitTax.taxLoss.get', _loss());
    await dialog.saveIncome('41 250 000,00');
    expect(rpc.lastParams('profitTax.priorYearIncome.set'), {
      'org': orgId,
      'year': 2026,
      'amount': '41250000.00',
    });
    expect(
      app.screen,
      showsText('Звітний період 2026: квартал (в обліковій політиці — рік)'),
    );
    expect(
      dialog.period.value,
      'Звітний період 2026: квартал (в обліковій політиці — рік)',
    );
    expect(
      app.screen,
      showsText(
        'Податкові різниці: застосовуються (обов\'язково: дохід перевищує '
        'ліміт)',
      ),
    );
    expect(
      dialog.differences.value,
      'Податкові різниці: застосовуються (обов\'язково: дохід перевищує '
      'ліміт)',
    );

    rpc.onValue(
      'profitTax.taxLoss.get',
      _loss(opening: '120000.00', entered: '120000.00'),
    );
    await dialog.saveTaxLoss('120 000');
    expect(rpc.lastParams('profitTax.taxLoss.set'), {
      'org': orgId,
      'year': 2026,
      'amount': '120000.00',
    });
    expect(
      app.screen,
      showsTextContaining('На 01.01.2026: 120${' '}000,00 грн'),
    );
    expect(
      dialog.taxLoss.value,
      contains('На 01.01.2026: 120${' '}000,00 грн'),
    );
  });

  testWidgets('without the right «Записати» of the income and of the loss is '
      'disabled with the reason of the server', (tester) async {
    final noRun = refusalOf('Запуск', 'обробки «Закриття місяця»');
    final rpc = closingRpc()
      ..onValue('profitTax.regime.get', _regime())
      ..onValue('profitTax.taxLoss.get', _loss())
      ..onValue('profitTax.otherDifferences.get', _other());
    refuseMethods(rpc, {
      'profitTax.priorYearIncome.set': noRun,
      'profitTax.taxLoss.set': noRun,
    });
    final app = await pumpApp(tester, rpc, location: '/closing');
    final dialog = await app
        .harness(ClosingPageHarness.kind)
        .openProfitTaxRegime();
    expect(dialog.incomeSaveButton.isEnabled, isFalse);
    expect(dialog.incomeSaveButton.tooltip, contains(noRun));
    expect(dialog.taxLossSaveButton.isEnabled, isFalse);
    expect(dialog.taxLossSaveButton.tooltip, contains(noRun));
    expect(rpc.count('profitTax.priorYearIncome.set'), 0);
  });

  testWidgets('«Інші тимчасові різниці»: the amounts carried from 2025 are '
      'shown with their year; a negative amount is recorded', (tester) async {
    final rpc = closingRpc()
      ..onValue('profitTax.regime.get', _regime())
      ..onValue('profitTax.taxLoss.get', _loss())
      ..onValue(
        'profitTax.otherDifferences.get',
        _other(
          applies: true,
          asset: '450.00',
          liability: '90.00',
          note: 'Оренда',
          enteredYear: 2025,
        ),
      )
      ..onValue('profitTax.otherDifferences.set', {
        'org': orgId,
        'year': 2026,
        'asset': '-360.00',
        'liability': '0.00',
        'note': 'Прощений борг',
      });
    final app = await pumpApp(tester, rpc, location: '/closing');
    final dialog = await app
        .harness(ClosingPageHarness.kind)
        .openProfitTaxRegime();
    expect(
      dialog.otherDifferences.value,
      'На 31.12.2026: актив 450,00 грн, зобов\'язання 90,00 грн '
      '(перенесено з 2025 року)',
    );
    await dialog.saveOtherDifferences(
      asset: '-360,00',
      liability: '',
      note: 'Прощений борг',
    );
    expect(rpc.lastParams('profitTax.otherDifferences.set'), {
      'org': orgId,
      'year': 2026,
      'asset': '-360.00',
      'liability': '0.00',
      'note': 'Прощений борг',
    });
  });

  testWidgets('«Інші тимчасові різниці» of a closed year are not entered; '
      'without the deferred tax they are not shown', (tester) async {
    final rpc = closingRpc()
      ..onValue('profitTax.regime.get', _regime())
      ..onValue('profitTax.taxLoss.get', _loss())
      ..onValue(
        'profitTax.otherDifferences.get',
        _other(applies: true, editable: false),
      );
    final app = await pumpApp(tester, rpc, location: '/closing');
    final dialog = await app
        .harness(ClosingPageHarness.kind)
        .openProfitTaxRegime();
    expect(app.screen, showsTextContaining('Грудень 2026 року закрито'));
    expect(dialog.otherDifferencesSaveButton, isNotShown);
  });

  testWidgets('a ФОП has no profit tax regime in «Закриття»', (tester) async {
    final rpc = closingRpc();
    final app = await pumpApp(
      tester,
      rpc,
      location: '/closing',
      store: const {
        'session.period': '2026-03',
        'session.organization': org2Id,
      },
    );
    final closing = app.harness(ClosingPageHarness.kind);
    expect(closing, isShown);
    expect(closing.profitTaxRegimeButton, isNotShown);
  });
}
