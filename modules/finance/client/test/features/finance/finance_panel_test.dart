import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';

import '../../../../../../engine/app/test/features/attachments/attachments_panel/attachments_panel_harness.dart';
import '../../../../../../engine/app/test/features/catalogs/catalog_item_page/object_entries_harness.dart';
import '../../../../../../engine/app/test/harness_core/harness.dart';
import '../../../../../../engine/app/test/support/app_fonts.dart';
import '../../../../../../engine/app/test/support/fake_rpc.dart';
import '../../../../../../engine/app/test/support/fixtures.dart';
import '../../../../../../engine/app/test/support/permits.dart';
import '../../../../../../engine/app/test/support/test_app.dart';
import 'finance_panel_harness.dart';
import 'schedule_preview_dialog/schedule_preview_dialog_harness.dart';

/// The contract every test of the finance card opens.
const financeContractId = '0192f000-0000-7000-8000-00000000f101';
const financeBankId = '0192f000-0000-7000-8000-00000000f1b1';

const _loans = ['LOAN_RECEIVED', 'LOAN_ISSUED'];

/// The core catalog «Договори» with the «Фінансові умови» extension of
/// `mod-finance`, a few of its fields.
final _contractType = <String, Object?>{
  'code': 'contract',
  'label': 'Договір',
  'labelPlural': 'Договори',
  'hierarchical': false,
  'orgScoped': true,
  'fields': [
    {
      'name': 'counterparty',
      'label': 'Контрагент',
      'kind': 'REF',
      'refType': 'counterparty',
    },
    {
      'name': 'finKind',
      'label': 'Вид фінансового договору',
      'kind': 'ENUM',
      'enumValues': [
        {'value': 'LOAN_RECEIVED', 'label': 'Кредит (позика) отримана'},
        {'value': 'LOAN_ISSUED', 'label': 'Позика видана'},
        {'value': 'DEPOSIT', 'label': 'Депозит (банківський вклад)'},
      ],
    },
    {
      'name': 'principal',
      'label': 'Сума договору (тіло)',
      'kind': 'AMOUNT',
      'visibleWhen': {'field': 'finKind', 'in': _loans},
    },
    {
      'name': 'rate',
      'label': 'Процентна ставка, % річних',
      'kind': 'DECIMAL',
      'visibleWhen': {'field': 'finKind', 'in': _loans},
    },
    {
      'name': 'startDate',
      'label': 'Дата видачі (початку)',
      'kind': 'DATE',
      'visibleWhen': {'field': 'finKind', 'in': _loans},
    },
  ],
};

/// Financial schedule document type (generic form from metadata).
final _scheduleType = <String, Object?>{
  'code': 'finance.schedule',
  'label': 'Графік платежів',
  'labelPlural': 'Графіки платежів',
  'module': 'finance',
  'fields': [
    {
      'name': 'contract',
      'label': 'Договір',
      'kind': 'REF',
      'refType': 'contract',
      'required': true,
    },
  ],
  'tables': <JsonMap>[],
  'basedOn': <String>[],
  'postable': true,
};

JsonMap _contract({bool finance = true}) => {
  'id': financeContractId,
  'code': 'КД-7',
  'name': 'Кредитний договір № 7',
  'isGroup': false,
  'parent': null,
  'deletionMark': false,
  'version': 2,
  'data': {
    'org': orgId,
    'counterparty': financeBankId,
    r'counterparty$': 'АТ «Банк Приклад»',
    if (finance) ...{
      'finKind': 'LOAN_RECEIVED',
      r'finKind$': 'Кредит (позика) отримана',
      'principal': '90000.00',
      'rate': '12',
      'startDate': '2026-01-15',
    },
  },
};

/// A differentiated schedule of 90 000.00 at 12 % a year, act/365, three
/// monthly payments of 30 000.00 (the server's numbers; the client only
/// shows them):
/// * 15.02: 90 000 × 12 % × 31 / 365 = 917.26;
/// * 15.03: 60 000 × 12 % × 28 / 365 = 552.33;
/// * 15.04: 30 000 × 12 % × 31 / 365 = 305.75;
/// interest 1 775.34, total 91 775.34.
final financeSchedule = <String, Object?>{
  'rows': [
    {
      'date': '2026-02-15',
      'days': 31,
      'principal': '30000.00',
      'interest': '917.26',
      'total': '30917.26',
      'balance': '60000.00',
    },
    {
      'date': '2026-03-15',
      'days': 28,
      'principal': '30000.00',
      'interest': '552.33',
      'total': '30552.33',
      'balance': '30000.00',
    },
    {
      'date': '2026-04-15',
      'days': 31,
      'principal': '30000.00',
      'interest': '305.75',
      'total': '30305.75',
      'balance': '0.00',
    },
  ],
  'totals': {
    'principal': '90000.00',
    'interest': '1775.34',
    'total': '91775.34',
  },
};

/// State on 20.03.2026: two payments made, 30 000.00 left (current), the
/// interest of 15.03–20.03 (5 days: 30 000 × 12 % × 5 / 365 = 49.32) is not
/// accrued yet.
final _state = <String, Object?>{
  'contract': financeContractId,
  'kind': 'LOAN_RECEIVED',
  'currency': 'UAH',
  'date': '2026-03-20',
  'principal': '30000.00',
  'principalCurrent': '30000.00',
  'principalLongTerm': '0.00',
  'overdue': '0.00',
  'overdueSince': null,
  'interestAccrued': '0.00',
  'interestToDate': '49.32',
  'next': {
    'date': '2026-04-15',
    'principal': '30000.00',
    'interest': '305.75',
    'total': '30305.75',
    'withheldTaxes': '0.00',
    'toPay': '30305.75',
  },
  'schedule': {'docId': null, 'date': '2026-01-15'},
};

/// A server for a contract card: the core catalog «Договори» with the
/// «Фінансові умови» of `mod-finance` (with [finance] the contract is a loan;
/// otherwise it is an ordinary one).
FakeRpc financeRpc({bool finance = true}) {
  final rpc = standardRpc()
    ..onValue('meta.catalogTypes', [...catalogTypes, _contractType])
    ..onValue('meta.documentTypes', [...documentTypes, _scheduleType])
    ..onValue('catalog.get', _contract(finance: finance))
    ..onValue('finance.schedule.calculate', financeSchedule)
    ..onValue('finance.contractState.get', _state)
    ..on(
      'doc.new',
      (p) => {
        'id': draftId,
        'type': p['type'],
        'org': p['org'],
        'number': '',
        'date': p['date'] ?? '2026-03-20',
        'seq': 0,
        'status': 'DRAFT',
        'deletionMark': false,
        'version': 0,
        'typeLabel': 'Графік платежів',
        'basedOn': null,
        'comment': '',
        'header': <String, Object?>{'contract': null},
        'tables': <String, Object?>{},
        'totals': <String, Object?>{},
      },
    )
    // The server dates the schedule by the issue of the chosen contract and
    // fills the rows of the preview.
    ..on('doc.recalculate', (p) {
      final doc = asJsonMap(p['doc']);
      final changed = p['changed'] as List? ?? const [];
      return {...doc, if (changed.contains('contract')) 'date': '2026-01-15'};
    });
  return rpc;
}

/// The params of «Картка аналітики».
final _cardParams = <JsonMap>[
  {'name': 'from', 'label': 'З', 'kind': 'DATE', 'required': true},
  {'name': 'to', 'label': 'По', 'kind': 'DATE', 'required': true},
  {
    'name': 'kind',
    'label': 'Вид аналітики',
    'kind': 'ENUM',
    'enumValues': [
      {'value': 'contract', 'label': 'Договори'},
    ],
  },
  {
    'name': 'value',
    'label': 'Значення',
    'kind': 'REF',
    'refTypeOf': 'kind',
    'required': true,
  },
];

const _cardLink = <String, Object?>{
  'kind': 'REPORT',
  'code': 'subconto_card',
  'param': 'value',
  'label': 'Картка аналітики',
};

/// The loan with all the panels a contract has: «Фінансові умови», the entries
/// of the contract and its files.
FakeRpc _fullCardRpc() {
  final rpc = financeRpc()
    ..onValue('meta.catalogTypes', [
      ...catalogTypes,
      {
        ..._contractType,
        'attachments': {'inDocuments': 'з договору'},
        'related': [_cardLink],
      },
    ])
    ..onValue('meta.reports', [
      ...reportsMeta,
      {
        'code': 'subconto_card',
        'label': 'Картка аналітики',
        'module': 'engine',
        'params': _cardParams,
      },
    ])
    ..onValue('meta.subcontoKinds', [
      {'code': 'contract', 'label': 'Договори', 'refType': 'contract'},
    ])
    ..onValue('attachment.list', {
      'owner': {'label': 'Договір: Кредитний договір № 7'},
      'items': <Object?>[],
      'limits': {
        'maxBytes': 20 * 1024 * 1024,
        'maxLabel': '20 МБ',
        'extensions': ['pdf'],
        'maxFiles': 10,
      },
      'addable': true,
    })
    ..onValue('report.run', {
      'title': 'Картка аналітики «Договори»: Кредитний договір № 7',
      'subtitle': 'ТОВ «Приклад Трейд», 01.01.2026–31.03.2026',
      'columns': [
        {'key': 'date', 'label': 'Дата', 'type': 'date'},
        {'key': 'document', 'label': 'Документ', 'type': 'string'},
        {'key': 'credit', 'label': 'Кредит', 'type': 'amount'},
      ],
      'rows': [
        for (var i = 1; i <= 12; i++)
          {
            'level': 0,
            'cells': {
              'date': '2026-01-${10 + i}',
              'document': 'Надходження на рахунок $i',
              'credit': '1000.00',
            },
          },
      ],
      'totals': {'credit': '12000.00'},
    });
  final sections = rpc.handlerOf('meta.sections')!;
  rpc.on(
    'meta.sections',
    (p) async => [
      ...asJsonList(await sections(p), 'sections'),
      {
        'code': 'cards',
        'label': 'Картки',
        'groups': [
          {
            'code': 'all',
            'label': 'Картки',
            'items': [
              {
                'kind': 'REPORT',
                'code': 'subconto_card',
                'label': 'Картка аналітики',
              },
            ],
          },
        ],
      },
    ],
  );
  return rpc;
}

FinanceContractPanelsHarness _finance(TestApp app) =>
    app.harness(FinanceContractPanelsHarness.kind);

void main() {
  // The heights of the panels are those of the program's font.
  setUpAll(loadAppFonts);

  testWidgets('a financial contract shows its state on the working date', (
    tester,
  ) async {
    final rpc = financeRpc();
    final app = await pumpApp(
      tester,
      rpc,
      location: '/catalogs/contract/$financeContractId',
    );
    final finance = _finance(app);
    expect(app.screen, showsText('Фінансові умови'));
    expect(finance.calcButton, isShown);
    expect(finance.createScheduleButton, isShown);
    expect(rpc.lastParams('finance.contractState.get'), {
      'contract': financeContractId,
      'date': '2026-03-20',
    });
    expect(finance.stateValue('finance-principal'), '30 000,00');
    expect(finance.stateValue('finance-current'), '30 000,00');
    expect(finance.stateValue('finance-long-term'), '0,00');
    expect(finance.stateValue('finance-interest-to-date'), '49,32');
    expect(
      finance.stateValue('finance-next'),
      '15.04.2026: 30 305,75 (основна сума 30 000,00, відсотки 305,75)',
    );
    expect(finance.stateValue('finance-schedule-ref'), 'діє з 15.01.2026');
  });

  for (final window in const [Size(1280, 700), Size(1920, 1080)]) {
    testWidgets(
      'the card of a loan shows its terms and the rows of its entries '
      'at ${window.width.toInt()}×${window.height.toInt()}',
      (tester) async {
        final app = await pumpApp(
          tester,
          _fullCardRpc(),
          location: '/catalogs/contract/$financeContractId',
          window: window,
        );
        final entries = app.harness(ObjectEntriesPanelHarness.kind);
        final finance = _finance(app);
        final state = finance.stateRect('finance-schedule-ref');
        expect(finance.calcButton, isShown);
        expect(state.top, greaterThan(finance.calcButton.rect.bottom));
        expect(state.bottom, lessThanOrEqualTo(entries.rect.top));
        expect(app.catalogItem.field('counterparty'), isShown);

        // Three rows of the entries are whole on the screen.
        final table = entries.table;
        expect(
          table.cell(2, 'credit').rect.bottom,
          lessThan(table.rect.bottom),
        );
        expect(table.rect.bottom, lessThanOrEqualTo(window.height));

        // The files are a tab beside the entries, as in a document.
        final tabs = app.screen.first(SectionTabsHarness.kind);
        expect(tabs.labels, ['Проводки', 'Файли']);
        await tabs.select('Файли');
        final files = app.harness(AttachmentsPanelHarness.kind);
        expect(files, showsText('Файлів немає. Додайте скан (Ins).'));
      },
    );
  }

  // 4 931,51 of interest, of them 887,67 PDFO and 246,58 military levy.
  testWidgets('the next payment to an individual is the sum after the '
      'withheld taxes', (tester) async {
    final rpc = financeRpc()
      ..onValue('finance.contractState.get', {
        ..._state,
        'next': {
          'date': '2026-12-01',
          'principal': '0.00',
          'interest': '4931.51',
          'total': '4931.51',
          'withheldTaxes': '1134.25',
          'toPay': '3797.26',
        },
      });
    final app = await pumpApp(
      tester,
      rpc,
      location: '/catalogs/contract/$financeContractId',
    );
    expect(
      _finance(app).stateValue('finance-next'),
      '01.12.2026: 3 797,26 (основна сума 0,00, відсотки 4 931,51, '
      'утримано ПДФО і військовий збір 1 134,25)',
    );
  });

  testWidgets('«Розрахувати графік» of a saved contract previews the '
      'schedule with totals; Esc closes it', (tester) async {
    final rpc = financeRpc();
    final app = await pumpApp(
      tester,
      rpc,
      location: '/catalogs/contract/$financeContractId',
    );
    final finance = _finance(app);
    final dialog = await finance.calculate();
    // Saved and unchanged: by the contract.
    expect(rpc.lastParams('finance.schedule.calculate'), {
      'contract': financeContractId,
    });
    expect(dialog, isShown);
    expect(dialog, showsText('15.03.2026'));
    expect(dialog, showsText('917,26'));
    expect(dialog, showsText('30 305,75'));
    expect(app.screen, showsText('Платежів: 3'));
    expect(app.screen, showsText('Відсотки: 1 775,34'));
    expect(app.screen, showsText('Разом: 91 775,34'));
    expect(dialog.createButton, isShown);

    await app.screen.keys.escape();
    expect(dialog, isNotShown);
    // The card stays open.
    expect(finance.calcButton, isShown);
  });

  testWidgets('keyboard: Tab reaches «Розрахувати графік», Enter opens the '
      'preview, Ctrl+Enter there creates the schedule document', (
    tester,
  ) async {
    final rpc = financeRpc();
    final app = await pumpApp(
      tester,
      rpc,
      location: '/catalogs/contract/$financeContractId',
    );
    final calc = _finance(app).calcButton;
    final keys = app.screen.keys;

    var tabs = 0;
    while (!calc.hasFocus && tabs < 40) {
      await keys.send(LogicalKeyboardKey.tab);
      await tester.pump();
      tabs++;
    }
    expect(calc.hasFocus, isTrue, reason: 'Tab не дійшов до кнопки');

    await keys.enter();
    expect(app.screen.schedulePreview, isShown);

    await keys.submit();
    expect(app.screen.schedulePreview, isNotShown);
    // The draft comes from the server: the client sends no date, and the
    // contract goes to the server as a change of the field, which gives the
    // date of the issue.
    expect(rpc.lastParams('doc.new'), {
      'type': 'finance.schedule',
      'org': orgId,
    });
    final recalc = asJsonMap(rpc.lastParams('doc.recalculate'));
    expect(recalc['changed'], ['contract']);
    expect(
      asJsonMap(asJsonMap(recalc['doc'])['header'])['contract'],
      financeContractId,
    );
    expect(app.location, '/documents/new/finance.schedule');
    // The new schedule has the contract filled in.
    expect(app.screen, showsText('Кредитний договір № 7', times: null));
  });

  testWidgets('without «Створення» of «Графік платежів» «Створити графік» is '
      'disabled with the reason, and the preview does not offer it', (
    tester,
  ) async {
    final noCreate = refusalOf('Створення', 'для документів «Графік платежів»');
    final rpc = financeRpc()
      ..on('doc.list', (p) {
        final types = p['types'];
        final list = page(const []);
        return types is List && types.contains('finance.schedule')
            ? createRefused(list, noCreate)
            : list;
      });
    final app = await pumpApp(
      tester,
      rpc,
      location: '/catalogs/contract/$financeContractId',
    );
    final finance = _finance(app);
    expect(finance.createScheduleButton.isEnabled, isFalse);
    expect(finance.createScheduleButton.tooltip, contains(noCreate));
    final dialog = await finance.calculate();
    expect(dialog, isShown);
    expect(dialog.createButton, isNotShown);
    expect(rpc.count('doc.new'), 0);
  });

  testWidgets('«Створити графік» needs the contract saved first', (
    tester,
  ) async {
    final rpc = financeRpc();
    final app = await pumpApp(
      tester,
      rpc,
      location: '/catalogs/contract/$financeContractId',
    );
    await app.catalogItem.field('rate').enterText('14');
    await _finance(app).createSchedule();
    expect(app.screen, showsText('Спершу запишіть договір (Ctrl+S)'));
    expect(rpc.count('doc.new'), 0);
  });
}
