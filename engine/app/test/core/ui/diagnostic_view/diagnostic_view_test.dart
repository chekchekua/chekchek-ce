// Tests `DiagnosticList` and `DiagnosticTile`: errors come first, a diagnostic
// says its cause and fix, its link opens the object, and an empty list says so.
import 'package:flutter_test/flutter_test.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/format/period.dart';
import 'package:oblik/core/models/models.dart';
import 'package:oblik/core/theme/app_theme.dart';
import 'package:oblik/core/ui/diagnostic_view/diagnostic_view.dart';

import '../../../harness_core/harness.dart';
import 'diagnostic_view_harness.dart';

Diagnostic _diagnostic(
  String severity,
  String message, {
  Map<String, Object?>? link,
}) => Diagnostic.fromJson({
  'severity': severity,
  'code': 'test_code',
  'message': message,
  'cause': 'причина',
  'fix': 'як виправити',
  'link': ?link,
});

/// Pumps the list on a page of a router; the other pages show their address.
Future<DiagnosticListHarness> _pump(
  WidgetTester tester,
  List<Diagnostic> diagnostics,
) async {
  final router = GoRouter(
    routes: [
      GoRoute(
        path: '/',
        builder: (_, _) => Scaffold(
          body: DiagnosticList(
            diagnostics: diagnostics,
            period: Period(2026, 11),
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
    MaterialApp.router(theme: AppTheme.of(), routerConfig: router),
  );
  return ScreenHarness(tester).first(DiagnosticListHarness.kind);
}

void main() {
  testWidgets('errors first, each with its cause and fix', (tester) async {
    final list = await _pump(tester, [
      _diagnostic('INFO', 'до відома'),
      _diagnostic('ERROR', 'помилка'),
      _diagnostic('WARNING', 'попередження'),
    ]);
    expect(
      [for (final t in list.tiles) t.texts.first],
      ['помилка', 'попередження', 'до відома'],
    );
    final first = list.first(DiagnosticTileHarness.kind);
    expect(first.hasText('Причина: причина'), isTrue);
    expect(first.hasText('Як виправити: як виправити'), isTrue);
  });

  testWidgets('the link of a report opens it for the closed month', (
    tester,
  ) async {
    final list = await _pump(tester, [
      _diagnostic(
        'ERROR',
        'помилка',
        link: {'kind': 'REPORT', 'code': 'trial_balance', 'params': {}},
      ),
    ]);
    await list.tiles.single.openLink();
    final address = Uri.parse(ScreenHarness(tester).texts.single);
    expect(address.path, '/reports/trial_balance');
    expect(address.queryParameters['from'], '2026-11-01');
    expect(address.queryParameters['to'], '2026-11-30');
  });

  testWidgets('one cause of several people is one tile; «Показати кожного» '
      'gives each with his link', (tester) async {
    Map<String, Object?> link(String id) => {
      'kind': 'REPORT',
      'code': 'trial_balance',
      'params': {'employee': id},
    };
    final list = await _pump(tester, [
      _diagnostic('WARNING', 'Бойко І. П.: не нараховано', link: link('1')),
      _diagnostic('WARNING', 'Лис О. В.: не нараховано', link: link('2')),
    ]);
    final tile = list.tiles.single;
    expect(tile.texts.first, 'Не нараховано');
    expect(tile.hasText('Стосується 2: Бойко І. П.; Лис О. В.'), isTrue);

    await tile.showEach();
    expect(
      [for (final t in list.tiles) t.texts.first],
      ['Бойко І. П.: не нараховано', 'Лис О. В.: не нараховано'],
    );
    await list.tiles.last.openLink();
    final address = Uri.parse(ScreenHarness(tester).texts.single);
    expect(address.queryParameters['employee'], '2');
  });

  testWidgets('an empty list says that there are no remarks', (tester) async {
    final list = await _pump(tester, const []);
    expect(list.tiles, isEmpty);
    expect(list.hasText('Зауважень немає'), isTrue);
  });
}
