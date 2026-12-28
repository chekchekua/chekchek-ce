// Tests «Ціна й дохід» in the card of a cost object: the records of the three
// registers in one table, Ins for a new one and Enter to change the selected.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/features/catalogs/cost_object_terms_panel/cost_object_terms_panel.dart';

import '../../../harness_core/harness.dart';
import '../../../support/dialog_host.dart';
import '../cost_object_term_dialog/cost_object_term_dialog_harness.dart';
import '../cost_object_terms_fixtures.dart';
import 'cost_object_terms_panel_harness.dart';

const _panel = CostObjectTermsPanel(org: termsOrg, object: termsObject);

void main() {
  testWidgets('the price, the method and the estimate by date', (tester) async {
    await pumpHost(
      tester,
      _panel,
      rpc: costObjectTermsRpc(
        prices: [
          {'validFrom': '2026-09-01', 'price': '900000.00'},
          {'validFrom': '2026-12-01', 'price': null},
        ],
        methods: [
          {
            'validFrom': '2026-10-01',
            'method': 'HOURLY',
            'hourPrice': '1200.00',
          },
        ],
        estimates: [
          {'validFrom': '2026-11-01', 'expectedCosts': '600000.00'},
        ],
      ),
    );
    final panel = ScreenHarness(tester).first(CostObjectTermsPanelHarness.kind);
    expect(panel.records.rowCount, 4);
    expect(panel.records.cell(0, 'Що задано').text, 'Ціна договору без ПДВ');
    expect(panel.records.cell(0, 'Значення').text, '900\u00a0000,00');
    expect(
      panel.records.cell(1, 'Значення').text,
      'За відпрацьованими годинами, 1\u00a0200,00 за годину',
    );
    expect(
      panel.records.cell(2, 'Що задано').text,
      'Очікувані загальні витрати',
    );
    expect(panel.records.cell(3, 'Значення').text, 'ціни немає');
  });

  testWidgets('Ins adds a record, Enter changes it', (tester) async {
    final rpc = costObjectTermsRpc();
    await pumpHost(tester, _panel, rpc: rpc);
    final screen = ScreenHarness(tester);
    final panel = screen.first(CostObjectTermsPanelHarness.kind);
    expect(panel.records.emptyText, contains('дохід визнають за актами'));
    await panel.records.insert();
    final dialog = screen.first(CostObjectTermDialogHarness.kind);
    await dialog.field('price').enterText('900000');
    await dialog.keys.submit();
    expect(panel.records.rowCount, 1);

    await panel.records.select(0);
    await panel.records.openSelected();
    expect(
      screen.first(CostObjectTermDialogHarness.kind).title,
      'Ціна договору без ПДВ',
    );
  });
}
