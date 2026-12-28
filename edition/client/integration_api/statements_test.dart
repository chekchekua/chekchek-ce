// «Звітність → Фінансова звітність»: the client models read the live
// `statements.*` and `profitTax.regime.get` / `profitTax.taxLoss.get` of the
// demo organization (ПКУ пп. 134.1.1, п. 140.4.4).
@Tags(['integration'])
library;

import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/format/calendar_date.dart';
import 'package:oblik/core/models/server_enums.g.dart';
import 'package:oblik_closing/features/profit_tax/profit_tax_api.dart';
import 'package:oblik_statements/features/statements/statements_api.dart';
import 'package:oblik_statements/features/statements/statements_models.dart';

import 'support/live_server.dart';

Future<void> main() async {
  final server = await LiveServer.connect();
  final skip = server == null ? LiveServer.skipReason : false;

  group('financial statements of the demo year', () {
    late StatementsServer api;
    late String org;
    late int year;

    setUpAll(() async {
      api = StatementsServer(server!.rpc);
      org = await server.orgId();
      year = await server.demoYear();
    });

    test('the package of the year: forms, columns, lines, controls', () async {
      final p = await api.packageGet(
        org: org,
        to: CalendarDate.parse('$year-12-31'),
      );
      expect(p.to, '$year-12-31');
      expect(StatementsFramework.values, contains(p.framework));
      final balance = p.forms.firstWhere((f) => f.isBalance);
      expect(balance.columns.map((c) => c.key), ['begin', 'end']);
      expect(balance.valueLines.map((l) => l.code), contains('1300'));
      expect(p.controls, isNotEmpty);
      expect(p.approvable, p.blocking.isEmpty);
    });

    test('comparatives typed in the screen are stored and read back', () async {
      final p = await api.packageGet(
        org: org,
        to: CalendarDate.parse('$year-12-31'),
      );
      final income = p.forms.firstWhere(
        (f) => f.kind == StatementsFormKind.income,
      );
      final r = comparativeLines(income, {'2000': '125 000,50'});
      await api.comparativesSet(
        org: org,
        form: income.form,
        year: year,
        month: 12,
        column: income.comparativeColumn,
        edition: income.edition,
        lines: r.lines,
      );
      final stored = comparativesOf(
        await api.comparativesGet(org: org, year: year),
        income,
        12,
      );
      expect('${stored['2000']?.exact}', '125000.50');
      // An empty list removes them.
      await api.comparativesSet(
        org: org,
        form: income.form,
        year: year,
        month: 12,
        column: income.comparativeColumn,
        edition: income.edition,
        lines: const [],
      );
      expect(
        comparativesOf(
          await api.comparativesGet(org: org, year: year),
          income,
          12,
        ),
        isEmpty,
      );
    });

    test('the category of the next year', () async {
      // The category of a year is counted from the year before: its books and
      // its average euro rate, which the server has for a finished year.
      final answer = await api.categoryGet(org: org, year: year + 1);
      expect(answer.computation.year, year + 1);
      expect(answer.recorded, isNull);
    });

    test('approval history and the run status', () async {
      final runs = (await api.approvalList(org: org, year: year)).runs;
      for (final r in runs) {
        expect(r.periodYear, year);
        expect(r.status.label, isNotEmpty);
      }
    });

    test('the profit tax regime and the tax loss of the year', () async {
      final profitTax = ProfitTaxApi(server!.rpc);
      final regime = await profitTax.profitTaxRegime(org, year);
      expect(regime.year, year);
      expect(regime.limit, '40000000.00');
      expect(ProfitTaxPeriod.values, contains(regime.period));
      final loss = await profitTax.taxLoss(org, year);
      expect(loss.year, year);
    });
  }, skip: skip);
}
