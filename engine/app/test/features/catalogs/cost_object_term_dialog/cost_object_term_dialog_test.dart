// Tests a record of the terms of a cost object: the fields of its kind, the
// method each kind is written with, and a saved record to change.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/features/catalogs/cost_object_term_dialog/cost_object_term_dialog.dart';
import 'package:oblik/features/catalogs/cost_object_terms_api.dart';

import '../../../harness_core/harness.dart';
import '../../../support/dialog_host.dart';
import '../../../support/fake_rpc.dart';
import '../cost_object_terms_fixtures.dart';
import 'cost_object_term_dialog_harness.dart';

Future<DialogAnswer<bool>> _open(
  WidgetTester tester,
  FakeRpc rpc, {
  CostObjectTerm? record,
}) => openDialog<bool>(
  tester,
  (c) => showCostObjectTermDialog(
    c,
    org: termsOrg,
    object: termsObject,
    today: '2026-12-20',
    record: record,
  ),
  rpc: rpc,
);

void main() {
  testWidgets('a price from the first day of the month', (tester) async {
    final rpc = costObjectTermsRpc();
    final answer = await _open(tester, rpc);
    final dialog = ScreenHarness(tester)
        .first(CostObjectTermDialogHarness.kind);
    expect(dialog.hasField('expectedCosts'), isFalse);
    expect(dialog.hasField('method'), isFalse);
    await dialog.field('price').enterText('900000');
    await dialog.keys.submit();
    expect(answer.value, isTrue);
    expect(rpc.lastParams('analytics.price.set'), {
      'org': termsOrg,
      'costObject': termsObject,
      'validFrom': '2026-12-01',
      'price': '900000.00',
    });
  });

  testWidgets('the price of an hour belongs to the method by hours', (
    tester,
  ) async {
    final rpc = costObjectTermsRpc();
    final answer = await _open(
      tester,
      rpc,
      record: const CostObjectTerm(
        kind: CostObjectTermKind.method,
        validFrom: '2026-10-01',
        method: 'HOURLY',
        hourPrice: '1200.00',
      ),
    );
    final dialog = ScreenHarness(tester)
        .first(CostObjectTermDialogHarness.kind);
    expect(dialog.title, 'Спосіб визнання доходу');
    expect(dialog.field('validFrom').isReadOnly, isTrue);
    expect(dialog.hasField('price'), isFalse);
    await dialog.field('hourPrice').enterText('1500');
    await dialog.keys.submit();
    expect(answer.value, isTrue);
    expect(rpc.lastParams('analytics.revenueMethod.set'), {
      'org': termsOrg,
      'costObject': termsObject,
      'validFrom': '2026-10-01',
      'method': 'HOURLY',
      'hourPrice': '1500.00',
    });
  });
}
