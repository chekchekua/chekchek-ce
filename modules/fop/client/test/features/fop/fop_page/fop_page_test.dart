import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/ui/ds/ds.dart';
import 'package:oblik/core/format/period.dart';
import 'package:oblik_fop/features/fop/fop_api.dart';
import 'package:oblik/core/models/server_enums.g.dart';
import 'package:oblik_fop/features/fop/fop_page/fop_page.dart';

import '../../../../../../../engine/app/test/harness_core/harness.dart';
import '../../../../../../../engine/app/test/support/fake_rpc.dart';
import '../../../../../../../engine/app/test/support/fixtures.dart';
import '../../../../../../../engine/app/test/support/fixtures_sections.dart';
import '../../../../../../../engine/app/test/support/permits.dart';
import '../../../../../../../engine/app/test/support/test_app.dart';
import 'fop_page_harness.dart';

/// A legal entity on the single tax: the server shows it the menu of a
/// legal entity with «Панель платника єдиного податку» (`fop.singleTaxPanelScreen`)
/// as its panel.
FakeRpc _legalSingleTax() {
  final menu = [
    for (final s in recordedSections('trade'))
      {
        ...s,
        'groups': [
          for (final g in asJsonList(s['groups'], 'groups'))
            {
              ...asJsonMap(g),
              'items': [
                for (final i in asJsonList(asJsonMap(g)['items'], 'items'))
                  {
                    ...asJsonMap(i),
                    if (asJsonMap(i)['code'] == 'fop.singleTaxPanelScreen')
                      'visible': true,
                  },
              ],
            },
        ],
      },
  ];
  return _rpc(kind: 'LEGAL')
    ..on('meta.sections', (p) => p['all'] == true ? menu : visibleOnly(menu));
}

/// ФОП 3 групи 5 %: дохід 6 200 000,00 з ліміту 1167 МЗП (ПКУ пп. 3 п. 291.4).
FakeRpc _rpc({
  bool exceeded = false,
  bool general = false,
  int group = 3,
  bool? employees,
  String kind = 'FOP',
  String? platformNote,
  String? platformIncome,
  String? rateNote,
  List<Map<String, Object?>> pastYear = const [],
}) {
  final rpc = standardRpc();
  rpc.on('catalog.list', (p) {
    if (p['type'] == 'organization') {
      return page([
        {
          'id': org2Id,
          'code': '0002',
          'name': kind == 'FOP' ? 'ФОП Тестова О. І.' : 'ТОВ «Тест»',
          'isGroup': false,
          'deletionMark': false,
          'data': {
            'kind': kind,
            'edrpou': kind == 'FOP' ? '1234567890' : '12345678',
            'taxSystem': general ? 'GENERAL' : 'SINGLE_$group',
            'vatPayer': false,
            'hasEmployees': ?employees,
          },
        },
      ]);
    }
    return page(const []);
  });
  rpc
    ..on(
      'fop.status.get',
      (p) => {
        'date': p['date'],
        'payer': true,
        'system': general ? 'GENERAL' : 'SINGLE',
        'group': general ? null : group,
        'rate': general ? null : 'WITHOUT_VAT',
        'vatPayer': false,
        'label': general
            ? 'загальна система оподаткування'
            : 'платник єдиного податку 3 групи, ставка 5 %',
        'fixedRate': rateNote == null ? null : '299.52',
        'fixedRateNote': ?rateNote,
        'validFrom': '2026-01-01',
        'document': 'doc-status',
        'limit': general
            ? null
            : {
                'group': 3,
                'limit': '9336000.00',
                'income': exceeded ? '9400000.00' : '6200000.00',
                'remaining': exceeded ? '0.00' : '3136000.00',
                'share': exceeded ? '100.69' : '66.41',
                if (exceeded) 'exceededOn': '2026-03-12',
                if (exceeded) 'transitionOn': '2026-04-01',
                'platformIncome': ?platformIncome,
                'platformIncomeNote': ?platformNote,
              },
      },
    )
    ..on(
      'fop.calendar.get',
      (p) => p['year'] == 2025
          ? pastYear
          : [
              // Everything due in the year, also for the year before.
              for (final o in pastYear)
                if ('${o['due']}'.startsWith('2026')) o,
              {
                'due': '2026-02-19',
                'kind': 'single_tax',
                'label': 'Єдиний податок 3 групи',
                'period': 'IV квартал 2025',
                'tax': 'single_tax_fop',
                'accrued': '15000.00',
                'paid': '15000.00',
                'balance': '0.00',
                'status': 'PAID',
              },
              {
                'due': '2026-05-11',
                'kind': 'declaration',
                'label': 'Декларація платника єдиного податку',
                'period': 'I квартал 2026',
                'tax': '',
                'accrued': '0',
                'paid': '0',
                'balance': '0',
                'status': 'DUE',
              },
              {
                'due': '2026-04-20',
                'kind': 'esv',
                'label': 'ЄСВ за себе',
                'period': 'I квартал 2026',
                'tax': 'esv_self',
                'accrued': '5707.02',
                'paid': '0.00',
                'balance': '5707.02',
                'status': 'DUE',
              },
              // A quarter not closed yet (nothing accrued, nothing paid) reads
              // «очікується», not «сплачено».
              {
                'due': '2027-02-19',
                'kind': 'single_tax',
                'label': 'Єдиний податок 3 групи',
                'period': '2026 рік',
                'tax': 'single_tax_fop',
                'accrued': '0.00',
                'paid': '0.00',
                'balance': '0.00',
                'status': 'PENDING',
              },
            ],
    );
  return rpc;
}

const _store = {'session.period': '2026-03', 'session.organization': org2Id};
const _january = {'session.period': '2026-01', 'session.organization': org2Id};

/// The calendar of 2025 in January 2026: the ЄСВ of the 4th quarter is overdue,
/// the taxes of the year are due in May (пп. 49.18.4, п. 179.7 ПКУ); both are
/// in the calendar of 2026 too. The advance of the 3rd quarter is paid.
const _debtsOf2025 = [
  {
    'due': '2025-10-20',
    'kind': 'pdfo',
    'label': 'ПДФО ФОП (загальна система)',
    'period': '3 квартал 2025',
    'tax': 'pdfo_fop',
    'accrued': '100.00',
    'paid': '100.00',
    'balance': '0.00',
    'status': 'PAID',
  },
  {
    'due': '2026-01-19',
    'kind': 'esv',
    'label': 'ЄСВ за себе',
    'period': '4 квартал 2025',
    'tax': 'esv_self',
    'accrued': '22000.00',
    'paid': '0.00',
    'balance': '22000.00',
    'status': 'OVERDUE',
  },
  {
    'due': '2026-05-11',
    'kind': 'pdfo',
    'label': 'ПДФО ФОП (загальна система)',
    'period': '2025 рік',
    'tax': 'pdfo_fop',
    'accrued': '6298.13',
    'paid': '0.00',
    'balance': '6298.13',
    'status': 'DUE',
  },
];

void main() {
  testWidgets('the panel shows the status, the limit and the next payments', (
    tester,
  ) async {
    final rpc = _rpc();
    final app = await pumpApp(tester, rpc, location: '/fop', store: _store);
    final fop = app.harness(FopPageHarness.kind);
    expect(rpc.lastParams('fop.status.get'), {
      'org': org2Id,
      'date': '2026-03-20',
    });
    expect(
      {
        for (final c in rpc.calls)
          if (c.method == 'fop.calendar.get') c.params['year'],
      },
      {2025, 2026},
      reason: 'the year of the period and what the year before left unpaid',
    );
    expect(
      app.screen,
      showsText('Платник єдиного податку 3 групи, ставка 5 %'),
    );
    expect(
      app.screen.countTextMatching(
        RegExp(r'6.200.000,00 з 9.336.000,00 \(66,41 %\)'),
      ),
      1,
    );
    expect(
      fop.limitText.value,
      matches(RegExp(r'6.200.000,00 з 9.336.000,00 \(66,41 %\)')),
    );
    // The next open obligations by due date: ЄСВ before the declaration.
    final texts = fop.nextCard.texts;
    final esv = texts.indexWhere((t) => t.startsWith('ЄСВ за себе'));
    final decl = texts.indexWhere((t) => t.startsWith('Декларація'));
    expect(esv, greaterThanOrEqualTo(0));
    expect(decl, greaterThan(esv));
    // A line shows the balance still to pay and its due date.
    expect(
      texts[esv],
      matches(
        RegExp(
          r'^ЄСВ за себе за I квартал 2026 — сплатити 5.707,02 до 20\.04\.2026$',
        ),
      ),
    );
    expect(
      texts[decl],
      'Декларація платника єдиного податку за I квартал 2026 — подати до '
      '11.05.2026',
    );
    expect(fop.calendar, isShown);
    expect(app.screen, showsText('сплачено', times: null));
    expect(app.screen, showsText('очікується'));
  });

  // The taxes of a year are due in the next one, so January is when the
  // accountant looks for them.
  testWidgets('in January the panel and «Головне» show what is still unpaid '
      'for the past year', (tester) async {
    void showsDebts(Harness card) {
      final texts = card.texts;
      final esv = texts.indexWhere(
        (t) => RegExp(
          r'^ЄСВ за себе за 4 квартал 2025 — сплатити 22.000,00 до 19\.01\.2026$',
        ).hasMatch(t),
      );
      final pdfo = texts.indexWhere(
        (t) =>
            RegExp(r'за 2025 рік — сплатити 6.298,13 до 11\.05\.2026$')
                .hasMatch(t),
      );
      expect(esv, greaterThanOrEqualTo(0), reason: '$texts');
      expect(pdfo, greaterThan(esv), reason: '$texts');
      expect(texts.join(), isNot(contains('3 квартал 2025')));
      expect(
        texts.where((t) => t.contains('4 квартал 2025')),
        hasLength(1),
        reason: 'a debt that is in both calendars is one line: $texts',
      );
    }

    var app = await pumpApp(
      tester,
      _rpc(pastYear: _debtsOf2025),
      location: '/fop',
      store: _january,
    );
    showsDebts(app.harness(FopPageHarness.kind).nextCard);

    app = await pumpApp(
      tester,
      _rpc(pastYear: _debtsOf2025),
      location: '/',
      store: _january,
    );
    showsDebts(app.harness(FopDashboardCardHarness.kind).card);
  });

  testWidgets('the status card warns of a monthly rate of an earlier year', (
    tester,
  ) async {
    const note = 'Якщо рішення ради — 9 %, ставка з 01.01.2027 — 332,19 грн';
    var app = await pumpApp(
      tester,
      _rpc(group: 1, rateNote: note),
      location: '/fop',
      store: _store,
    );
    var fop = app.harness(FopPageHarness.kind);
    expect(fop.rateNote, isShown);
    expect(fop.statusCard.texts, contains(note));

    app = await pumpApp(tester, _rpc(), location: '/fop', store: _store);
    fop = app.harness(FopPageHarness.kind);
    expect(fop.rateNote, isNotShown);
  });

  testWidgets('without «Створення» the status and the manual income entry '
      'are disabled with the reason of the server', (tester) async {
    final noStatus = refusalOf(
      'Створення',
      'для документів «Податковий статус»',
    );
    final noEntry = refusalOf(
      'Створення',
      'для документів «Запис книги доходів»',
    );
    final rpc = _rpc()
      ..on('doc.list', (p) {
        final types = p['types'];
        if (types is List && types.contains('tax_status')) {
          return createRefused(page(const []), noStatus);
        }
        if (types is List && types.contains('fop.income_entry')) {
          return createRefused(page(const []), noEntry);
        }
        return page(const []);
      });
    final app = await pumpApp(tester, rpc, location: '/fop', store: _store);
    final fop = app.harness(FopPageHarness.kind);
    expect(fop.newStatusButton.isEnabled, isFalse);
    expect(fop.newStatusButton.tooltip, noStatus);
    expect(fop.incomeEntryLink.isEnabled, isFalse);
    expect(fop.incomeEntryLink.tooltip, noEntry);
    // A link that only opens something stays enabled.
    expect(fop.incomeBookLink.isEnabled, isTrue);
  });

  testWidgets('an exceeded limit names the date and the transition '
      '(ПКУ п. 293.4, пп. 298.2.3)', (tester) async {
    final app = await pumpApp(
      tester,
      _rpc(exceeded: true),
      location: '/fop',
      store: _store,
    );
    final fop = app.harness(FopPageHarness.kind);
    expect(fop.limitExceeded, isShown);
    expect(app.screen, showsTextContaining('Ліміт перевищено 12.03.2026'));
    expect(app.screen, showsTextContaining('з 01.04.2026'));
    expect(fop.limitExceeded.value, contains('Ліміт перевищено 12.03.2026'));
    expect(fop.limitExceeded.value, contains('з 01.04.2026'));
  });

  testWidgets('an excess that only the income through digital platforms makes '
      'is not taxed at 15 % (ПКУ п. 292.17)', (tester) async {
    final app = await pumpApp(
      tester,
      _rpc(exceeded: true, platformIncome: '300000.00'),
      location: '/fop',
      store: _store,
    );
    final fop = app.harness(FopPageHarness.kind);
    expect(fop.limitPlatformIncome.value, contains('300\u00a0000,00'));
    expect(fop.limitExceeded.value, contains('ставка 15 % не застосовується'));
    expect(fop.limitExceeded.value, contains('з 01.04.2026'));
  });

  testWidgets('the limit reminds of the income through digital platforms '
      '(ПКУ п. 292.17), only when the server says so', (tester) async {
    const note = 'Якщо такий дохід є, внесіть його документом';
    var app = await pumpApp(
      tester,
      _rpc(platformNote: note),
      location: '/fop',
      store: _store,
    );
    expect(app.harness(FopPageHarness.kind).limitPlatformNote.value, note);

    app = await pumpApp(tester, _rpc(), location: '/fop', store: _store);
    expect(app.harness(FopPageHarness.kind).limitPlatformNote, isNotShown);
  });

  // A legal entity on the single tax is not a ФОП. The title is the label of
  // the panel in the server's menu for the organization; the client does not
  // choose it by the organization's kind.
  testWidgets('a legal entity on the single tax has «Панель платника '
      'єдиного податку», a ФОП — «Панель ФОП»: the label of the menu', (
    tester,
  ) async {
    const legal = 'Панель платника єдиного податку: ліміт, податки, строки';
    var app = await pumpApp(
      tester,
      _legalSingleTax(),
      location: '/fop',
      store: _store,
    );
    expect(app.harness(FopPageHarness.kind).title, legal);
    app = await pumpApp(
      tester,
      _legalSingleTax(),
      location: '/',
      store: _store,
    );
    expect(app.harness(FopDashboardCardHarness.kind).openPanel.label, legal);
    // The button has an address, so a script finds it without a screenshot.
    expect(app.screen.hasId('action:dashboard-fop-open'), isTrue);

    const fop = 'Панель ФОП: ліміт, податки, строки';
    app = await pumpApp(tester, _rpc(), location: '/fop', store: _store);
    expect(app.harness(FopPageHarness.kind).title, fop);
    app = await pumpApp(tester, _rpc(), location: '/', store: _store);
    expect(app.harness(FopDashboardCardHarness.kind).openPanel.label, fop);
  });

  testWidgets('ЄСВ for himself is offered to a ФОП, not to a company', (
    tester,
  ) async {
    var app = await pumpApp(
      tester,
      _legalSingleTax(),
      location: '/fop',
      store: _store,
    );
    final company = app.harness(FopPageHarness.kind);
    expect(company.incomeBookLink, isShown);
    expect(company.esvBaseLink, isNotShown);

    app = await pumpApp(tester, _rpc(), location: '/fop', store: _store);
    expect(app.harness(FopPageHarness.kind).esvBaseLink, isShown);
  });

  testWidgets('a ФОП on the general system has the book of income and '
      'expenses, no declaration of the single tax and no limit', (
    tester,
  ) async {
    var app = await pumpApp(
      tester,
      _rpc(general: true),
      location: '/fop',
      store: _store,
    );
    final general = app.harness(FopPageHarness.kind);
    expect(general.incomeExpenseBookLink, isShown);
    expect(general.incomeBookLink, isNotShown);
    expect(general.declarationsLink, isNotShown);
    expect(general.limitText, isNotShown);

    app = await pumpApp(
      tester,
      _rpc(general: true),
      location: '/',
      store: _store,
    );
    final dashboard = app.harness(FopDashboardCardHarness.kind);
    expect(dashboard.card.title, 'Податки й платежі');
    expect(dashboard.limit, isNotShown);

    app = await pumpApp(tester, _rpc(), location: '/fop', store: _store);
    final single = app.harness(FopPageHarness.kind);
    expect(single.incomeExpenseBookLink, isNotShown);
    expect(single.incomeBookLink, isShown);
    expect(single.declarationsLink, isShown);
  });

  testWidgets('«Головне» of a single-tax payer links the panel', (
    tester,
  ) async {
    final app = await pumpApp(
      tester,
      _rpc(),
      location: '/section/main',
      store: _store,
    );
    // The server's menu for a ФОП (engine/app/test/support/meta/sections_fop.json) is
    // longer than the window, so the test scrolls to the item.
    final panel = sectionItem(app.screen, 'processor', 'fop.panelScreen');
    expect(panel, showsText('Панель ФОП: ліміт, податки, строки'));
    await panel.ensureVisible();
    await panel.tap();
    expect(app.location, '/fop');
  });

  testWidgets('«Головна» of a single-tax payer shows the limit and the '
      'nearest payments (fop.md §20.2)', (tester) async {
    final app = await pumpApp(tester, _rpc(), location: '/', store: _store);
    final dashboard = app.harness(FopDashboardCardHarness.kind);
    expect(dashboard.card, isShown);
    expect(
      app.screen.countTextMatching(
        RegExp(r'Ліміт: 6.200.000,00 з 9.336.000,00'),
      ),
      1,
    );
    expect(
      dashboard.limit.value,
      matches(RegExp(r'Ліміт: 6.200.000,00 з 9.336.000,00')),
    );
    // The amount is to pay
    expect(
      app.screen,
      showsTextContaining('ЄСВ за себе за I квартал 2026 — сплатити 5'),
    );
  });

  test('the panel date is the end of the period, but not after today', () {
    expect(
      fopPanelDate(Period(2025, 12), DateTime(2026, 10, 30)),
      '2025-12-31',
    );
    expect(
      fopPanelDate(Period(2026, 10), DateTime(2026, 10, 30)),
      '2026-10-30',
    );
  });

  test('the limit of a year that has not begun is taken on 1 January', () {
    final today = DateTime(2026, 12, 27);
    expect(fopStatusDate(Period(2027, 1), today), '2027-01-01');
    expect(fopStatusDate(Period(2027, 3), today), '2027-01-01');
    expect(fopStatusDate(Period(2026, 12), today), '2026-12-27');
    expect(fopStatusDate(Period(2026, 11), today), '2026-11-30');
    expect(fopPanelDate(Period(2027, 1), today), '2026-12-27');
  });

  testWidgets('a working year that has not begun shows its own limit without '
      'the dates of an income', (tester) async {
    final app = await pumpApp(
      tester,
      _rpc(),
      location: '/fop',
      store: {'session.period': '2099-01', 'session.organization': org2Id},
    );
    final range = app.harness(FopPageHarness.kind).limitRange.value;
    expect(range, startsWith('Ліміт 2099 року, рік ще не почався. Залишок'));
    expect(range, isNot(contains('Дохід з')));
  });

  test('upcoming on the panel date: unpaid past deadlines first, then '
      'payments and declarations by deadline', () {
    FopObligation o(
      String due,
      String status,
      String label, {
      String kind = 'esv',
    }) => FopObligation(
      due: due,
      kind: kind,
      label: label,
      period: '',
      accrued: '1',
      paid: '0',
      balance: '1',
      status: FopObligationStatus.parse(status),
    );
    final list = upcomingObligations([
      o('2026-05-01', 'OVERDUE', 'C'),
      o('2026-01-01', 'PAID', 'paid'),
      o('2026-04-01', 'DUE', 'B'),
      o('2026-02-01', 'OVERDUE', 'A'),
      o('2026-03-01', 'PAST', 'old declaration', kind: 'declaration'),
      o('2026-04-10', 'PAST', 'D', kind: 'declaration'),
      o('2026-06-01', 'DUE', 'E'),
    ], '2026-03-20');
    // The server marks C overdue as of its own date; on 20.03.2026 it is
    // still ahead.
    expect([for (final x in list) x.label], ['A', 'B', 'D']);

    // The list is not cut inside the day of its third item: the single tax and
    // the levy, both on 19.11, are shown, in the server's order.
    final september = upcomingObligations([
      o('2026-10-19', 'OVERDUE', 'ЄСВ'),
      o('2026-11-09', 'DUE', 'Декларація', kind: 'declaration'),
      o('2026-11-19', 'DUE', 'ЄП', kind: 'single_tax'),
      o('2026-11-19', 'DUE', 'ВЗ', kind: 'military_levy'),
      o('2027-01-19', 'DUE', 'ЄСВ IV'),
    ], '2026-09-30');
    expect(
      [for (final x in september) x.label],
      ['ЄСВ', 'Декларація', 'ЄП', 'ВЗ'],
    );

    // A return that is filed is no longer ahead.
    final filed = upcomingObligations([
      o('2027-01-19', 'DUE', 'ЄСВ'),
      o('2027-02-09', 'FILED', 'Декларація', kind: 'declaration'),
      o('2027-02-19', 'DUE', 'ЄП', kind: 'single_tax'),
    ], '2027-01-05');
    expect([for (final x in filed) x.label], ['ЄСВ', 'ЄП']);
  });

  testWidgets('the page leads to the calendar with every deadline of a ФОП, '
      'also of an employer and of a payer of VAT', (tester) async {
    final app = await pumpApp(tester, _rpc(), location: '/fop', store: _store);
    final fop = app.harness(FopPageHarness.kind);
    await fop.reportingCalendarLink.tap();
    expect(app.location, '/regforms/calendar');
  });

  testWidgets(
    '«Податкова відпустка» only for groups 1–2 without employees (п. 295.5 ПКУ)',
    (tester) async {
      var app = await pumpApp(tester, _rpc(), location: '/fop', store: _store);
      var fop = app.harness(FopPageHarness.kind);
      expect(fop.holidayLink, isNotShown, reason: 'group 3');
      expect(fop.incomeBookLink, isShown);

      app = await pumpApp(
        tester,
        _rpc(group: 2, employees: true),
        location: '/fop',
        store: _store,
      );
      fop = app.harness(FopPageHarness.kind);
      expect(fop.holidayLink, isNotShown, reason: 'group 2 with employees');

      app = await pumpApp(
        tester,
        _rpc(group: 2, employees: false),
        location: '/fop',
        store: _store,
      );
      fop = app.harness(FopPageHarness.kind);
      expect(fop.holidayLink, isShown);
    },
  );

  testWidgets('the cards of the panel share the whole width of the page; on '
      'a narrow one they stack', (tester) async {
    final app = await pumpApp(tester, _rpc(), location: '/fop', store: _store);
    final fop = app.harness(FopPageHarness.kind);
    final status = fop.statusCard.rect;
    final limit = fop.limitCard.rect;
    final next = fop.nextCard.rect;
    // One row, equal widths, wider than the old fixed 360 px.
    expect(status.top, limit.top);
    expect(limit.top, next.top);
    expect(status.width, closeTo(next.width, 1));
    expect(status.width, greaterThan(360));
    // The row reaches the right edge of the calendar below it.
    expect(next.right, closeTo(fop.calendar.rect.right, 24));

    expect(panelCardWidth(1000, 3), closeTo((1000 - 2 * 16) / 3, 16));
    expect(panelCardWidth(500, 3), closeTo(500, 1));
    // Two fit in a row, and the third takes the whole row below them (a tablet
    // held upright), not half of it.
    expect(panelCardWidth(700, 3), closeTo((700 - DsPage.gap) / 2, 1));
    expect(panelCardWidth(700, 3, index: 2), closeTo(700, 1));
  });

  // On a phone the amounts and the state of the calendar were behind the right
  // edge.
  testWidgets('a phone: the calendar is a card a line — the due date and '
      'what, the balance, the period and the state', (tester) async {
    final app = await pumpApp(
      tester,
      _rpc(),
      location: '/fop',
      store: _store,
      window: WindowSize.phone,
    );
    final calendar = await app.harness(FopPageHarness.kind).scrollToCalendar();
    expect(calendar.showsCards, isTrue);
    final esv = calendar.card(calendar.rowWithText('ЄСВ за себе').position);
    expect(esv.title, '20.04.2026 · ЄСВ за себе');
    expect(esv.amount.replaceAll(RegExp(r'\s'), ''), '5707,02');
    expect(esv.detail, startsWith('I квартал 2026 · '));
  });

  testWidgets('the desktop: the calendar is a table, its columns in their '
      'order', (tester) async {
    final app = await pumpApp(tester, _rpc(), location: '/fop', store: _store);
    final calendar = app.harness(FopPageHarness.kind).calendarTable;
    expect(calendar.showsCards, isFalse);
    expect(calendar.shownColumns, calendar.columns);
  });
}
