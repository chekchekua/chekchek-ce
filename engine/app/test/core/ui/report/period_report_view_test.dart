// Tests `PeriodReportView`: the report is formed with the parameters of the
// session that it declares and the extra ones, and the link opens the same
// report in the viewer.
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/format/period.dart';
import 'package:oblik/core/providers.dart';
import 'package:oblik/core/theme/app_theme.dart';
import 'package:oblik/core/ui/input_mode/input_mode.dart';
import 'package:oblik/core/ui/report/period_report_view.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fake_change_feed.dart';
import '../../../support/fake_rpc.dart';
import 'embedded_report_harness.dart';
import 'period_report_view_harness.dart';

const _org = '0192f000-0000-7000-8000-000000000001';

void main() {
  testWidgets('formed for the period; opens in the reports with the same '
      'parameters', (tester) async {
    final rpc = FakeRpc()
      ..onValue('meta.reports', [
        {
          'code': 'test.report',
          'label': 'Тестовий звіт',
          'params': [
            {'name': 'org', 'label': 'Організація', 'type': 'uuid'},
            {'name': 'from', 'label': 'З', 'type': 'date'},
            {'name': 'to', 'label': 'По', 'type': 'date'},
          ],
        },
      ])
      ..onValue('report.run', {
        'title': 'Тестовий звіт за березень',
        'columns': [
          {'key': 'name', 'label': 'Показник', 'type': 'string'},
        ],
        'rows': [
          {
            'cells': {'name': 'Випуск'},
          },
        ],
      });
    FakeChangeFeed().install(rpc);
    final router = GoRouter(
      routes: [
        GoRoute(
          path: '/',
          builder: (_, _) => Scaffold(
            body: PeriodReportView(
              reportKey: (
                org: _org,
                period: Period(2026, 3),
                code: 'test.report',
                extra: 'division=7',
              ),
            ),
          ),
        ),
        GoRoute(
          path: '/reports/:code',
          builder: (_, state) => Scaffold(body: Text('${state.uri}')),
        ),
      ],
    );
    addTearDown(router.dispose);
    await tester.pumpWidget(
      ProviderScope(
        overrides: [rpcProvider.overrideWithValue(rpc)],
        child: MaterialApp.router(
          theme: AppTheme.of(),
          builder: (context, child) => InputModeScope(child: child!),
          routerConfig: router,
        ),
      ),
    );
    await tester.pumpAndSettle();

    final screen = ScreenHarness(tester);
    final view = screen.first(PeriodReportViewHarness.kind);
    final report = view.first(EmbeddedReportHarness.kind);
    expect(report.title.hasText('Тестовий звіт за березень'), isTrue);
    final params = rpc.lastParams('report.run')['params'] as Map;
    expect(params, {
      'org': _org,
      'from': '2026-03-01',
      'to': '2026-03-31',
      'division': '7',
    });

    await view.openInReportsButton.tap();
    final address = Uri.parse(screen.texts.single);
    expect(address.path, '/reports/test.report');
    expect(address.queryParameters['division'], '7');
    expect(address.queryParameters['from'], '2026-03-01');
  });
}
