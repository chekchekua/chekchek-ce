// «Календар звітності» of a ФОП, whose own taxes are in the calendar of the module `fop`.
import 'package:flutter_test/flutter_test.dart';

import '../../../../../../engine/app/test/harness_core/harness.dart';
import '../../../../../../engine/app/test/support/fake_rpc.dart';
import '../../../../../../engine/app/test/support/fixtures.dart';
import '../../../../../../engine/app/test/support/test_app.dart';
import '../../../../../../engine/app/test/features/regforms/regforms_calendar_page/regforms_calendar_page_harness.dart';

/// The lines of a ФОП (the second organization): its own taxes, which the
/// module `fop` gives to the server, and [more].
FakeRpc _fopRpc({List<Object?> more = const <Object?>[]}) {
  final rpc = standardRpc();
  final catalogs = rpc.handlerOf('catalog.list')!;
  return rpc
    ..on('catalog.list', (p) async {
      if (p['type'] != 'organization') return catalogs(p);
      return page([
        {
          'id': org2Id,
          'code': '0002',
          'name': 'ФОП Петренко',
          'isGroup': false,
          'deletionMark': false,
          'data': {
            'kind': 'FOP',
            'edrpou': '1234567890',
            'taxSystem': 'SINGLE_1',
            'vatPayer': false,
            'hasEmployees': false,
          },
        },
      ]);
    })
    ..onValue('regforms.calendar.list', [
      {
        'kind': 'PAY',
        'own': true,
        'form': 'F0103407',
        'title': 'Єдиний податок групи 1',
        'period': '2026-12',
        'periodLabel': 'грудень 2026',
        'due': '2026-12-20',
        'state': 'OVERDUE',
        'stateLabel': 'прострочено',
        'tax': 'single_tax_fop',
        'accrued': '332.80',
        'paid': '0.00',
        'balance': '332.80',
      },
      ...more,
    ])
    ..onValue('fop.status.get', {
      'date': '2026-12-31',
      'payer': true,
      'label': 'платник єдиного податку 1 групи',
    })
    ..onValue('fop.calendar.get', <Object?>[]);
}

const _fopStore = {'session.period': '2026-12', 'session.organization': org2Id};

void main() {
  testWidgets('the own taxes of a ФОП are lines of the calendar, one count of '
      'the overdue; Enter opens the tax calendar of the ФОП', (tester) async {
    final app = await pumpApp(
      tester,
      _fopRpc(),
      location: '/regforms/calendar',
      store: _fopStore,
    );
    final calendar = app.harness(RegformsCalendarPageHarness.kind);
    expect(calendar.table, showsText('Єдиний податок групи 1'));
    expect(calendar.overdue, showsText('Прострочено: 1'));
    expect(
      calendar.details,
      showsText('Enter — відкрити «Податковий календар»'),
    );
    expect(calendar.filedButton.isEnabled, isFalse);
    await calendar.keys.enter();
    expect(app.location, '/fop');
  });

  testWidgets('the declaration of a ФОП opens its package and can be marked '
      'filed; the overdue of both kinds are counted together', (tester) async {
    final app = await pumpApp(
      tester,
      _fopRpc(
        more: [
          {
            'kind': 'FILE',
            'own': true,
            'form': 'F0103407',
            'title': 'Декларація платника ЄП за 2025 рік (F0103407)',
            'period': '2025-Y',
            'periodLabel': '2025 рік',
            'due': '2026-12-01',
            'state': 'OVERDUE',
            'stateLabel': 'прострочено',
          },
        ],
      ),
      location: '/regforms/calendar',
      store: _fopStore,
    );
    final calendar = app.harness(RegformsCalendarPageHarness.kind);
    expect(calendar.overdue, showsText('Прострочено: 2'));
    await calendar.table
        .rowWithText('Декларація платника ЄП за 2025 рік (F0103407)')
        .select();
    expect(calendar.filedButton.isEnabled, isTrue);
  });
}
