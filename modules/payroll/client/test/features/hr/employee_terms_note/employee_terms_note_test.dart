// Tests the line of an employee's card about the terms of the last transfer in
// force: the card keeps the terms from before the first one.
import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/routes.dart';
import 'package:oblik/core/rpc/rpc_exception.dart';

import '../../../../../../../engine/app/test/harness_core/harness.dart';
import '../../../../../../../engine/app/test/support/fake_rpc.dart';
import '../../../../../../../engine/app/test/support/fixtures.dart';
import '../../../../../../../engine/app/test/support/fixtures_hr.dart';
import '../../../../../../../engine/app/test/support/test_app.dart';
import 'employee_terms_note_harness.dart';

const _employeeType = <String, Object?>{
  'code': 'employee',
  'label': 'Працівник',
  'labelPlural': 'Працівники',
  'hierarchical': false,
  'orgScoped': true,
  'fields': [
    {
      'name': 'division',
      'label': 'Підрозділ',
      'kind': 'REF',
      'refType': 'division',
    },
    {
      'name': 'position',
      'label': 'Посада',
      'kind': 'REF',
      'refType': 'position',
    },
    {'name': 'salary', 'label': 'Оклад', 'kind': 'AMOUNT'},
  ],
};

/// The card as at the hire: another division, the same position and salary.
const _card = <String, Object?>{
  'id': hrEmp1,
  'type': 'employee',
  'code': '0001',
  'name': 'Коваленко Ірина Петрівна',
  'org': orgId,
  'isGroup': false,
  'parent': null,
  'deletionMark': false,
  'version': 1,
  'data': {
    'division': '0192f000-0000-7000-8000-000000000999',
    r'division$': 'Склад',
    'position': hrPosAccountant,
    r'position$': 'Бухгалтер',
    'salary': '20000.00',
  },
};

JsonMap _transfer(String number, String from) => {
  'doc': '0192f000-0000-7000-8000-000000000672',
  'docType': 'hr.transfer',
  'number': number,
  'date': from,
  'effectiveDate': from,
  'employee': hrEmp1,
  'event': 'TRANSFER',
  r'event$': 'Переведення',
  'changes': <Object?>[],
};

FakeRpc _rpc({List<JsonMap> transfers = const [], JsonMap card = _card}) {
  final file = personalCard();
  return hrRpc()
    ..onValue('meta.catalogTypes', [...catalogTypes, _employeeType])
    ..onValue('hr.personalCard.get', {
      ...file,
      'history': [...asJsonList(file['history']), ...transfers],
    })
    ..on('catalog.get', (_) => card);
}

Future<TestApp> _open(WidgetTester tester, FakeRpc rpc) async {
  final app = await pumpApp(
    tester,
    rpc,
    location: AppRoutes.catalog('employee'),
  );
  unawaited(app.router.push(AppRoutes.catalogItem('employee', hrEmp1)));
  await tester.pumpAndSettle();
  expect(app.catalogItem, isShown);
  return app;
}

void main() {
  testWidgets('after a transfer: from when, what differs from the card and by '
      'which order', (tester) async {
    final app = await _open(
      tester,
      _rpc(transfers: [_transfer('КП-000001', '2026-03-01')]),
    );
    expect(
      app.harness(EmployeeTermsNoteHarness.kind).text,
      'З 01.03.2026 діють інші умови: підрозділ «Бухгалтерія» (кадрове '
      'переведення КП-000001). У картці — умови до першого переведення.',
    );
    expect(app.catalogItem.field('division').text, 'Склад');
  });

  testWidgets('no transfer, or one that is not in force yet: no line', (
    tester,
  ) async {
    final app = await _open(
      tester,
      _rpc(transfers: [_transfer('КП-000002', '2026-12-01')]),
    );
    expect(app.harness(EmployeeTermsNoteHarness.kind).isNoteShown, isFalse);
  });

  testWidgets('the card has the terms in force: no line', (tester) async {
    final app = await _open(
      tester,
      _rpc(
        transfers: [_transfer('КП-000001', '2026-03-01')],
        card: {
          ..._card,
          'data': {...asJsonMap(_card['data']), 'division': hrDivision},
        },
      ),
    );
    expect(app.harness(EmployeeTermsNoteHarness.kind).isNoteShown, isFalse);
  });

  testWidgets('no right to the personal file: the card as before', (
    tester,
  ) async {
    final rpc = _rpc()
      ..on('hr.personalCard.get', (_) {
        throw const RpcException(
          code: 1003,
          message: 'Немає права на «Особову справу»',
        );
      });
    final app = await _open(tester, rpc);
    expect(app.harness(EmployeeTermsNoteHarness.kind).isNoteShown, isFalse);
    expect(app.catalogItem.field('division').text, 'Склад');
  });
}
