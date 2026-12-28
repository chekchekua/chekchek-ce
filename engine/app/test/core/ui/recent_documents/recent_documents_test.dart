// Tests `RecentDocumentsTable`: what it asks `doc.list` for, the documents in
// the order of the ids given, the text of an empty list, and a double click
// that opens a document.
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:go_router/go_router.dart';
import 'package:intl/date_symbol_data_local.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/menu.dart';
import 'package:oblik/core/providers.dart';
import 'package:oblik/core/theme/app_theme.dart';
import 'package:oblik/core/ui/input_mode/input_mode.dart';
import 'package:oblik/core/ui/recent_documents/recent_documents.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fake_change_feed.dart';
import '../../../support/fake_rpc.dart';
import '../../../support/fixtures.dart';
import 'recent_documents_harness.dart';

const _org = '0192f000-0000-7000-8000-000000000001';
const _first = '0192f000-0000-7000-8000-000000000811';
const _second = '0192f000-0000-7000-8000-000000000812';

JsonMap _document(String id, String number) => {
  'id': id,
  'type': 'test.note',
  'typeLabel': 'Записка',
  'number': number,
  'date': '2026-03-02',
  'status': 'POSTED',
  'total': '1500.00',
};

Future<ScreenHarness> _pump(
  WidgetTester tester,
  FakeRpc rpc, {
  List<String>? ids,
}) async {
  await initializeDateFormatting('uk_UA');
  FakeChangeFeed().install(rpc);
  final router = GoRouter(
    routes: [
      GoRoute(
        path: '/',
        builder: (_, _) => Scaffold(
          body: RecentDocumentsTable(
            org: _org,
            types: const ['test.note'],
            limit: 10,
            ids: ids,
          ),
        ),
      ),
      GoRoute(
        path: '/documents/:id',
        builder: (_, state) => Scaffold(body: Text('${state.uri}')),
      ),
    ],
  );
  addTearDown(router.dispose);
  await tester.pumpWidget(
    ProviderScope(
      overrides: [
        rpcProvider.overrideWithValue(rpc),
        // The menu hides nothing.
        menuAccessProvider.overrideWith((ref) => null),
      ],
      child: MaterialApp.router(
        theme: AppTheme.of(),
        builder: (context, child) => InputModeScope(child: child!),
        routerConfig: router,
      ),
    ),
  );
  await tester.pumpAndSettle();
  return ScreenHarness(tester);
}

void main() {
  testWidgets('the latest of the types; a double click opens the document', (
    tester,
  ) async {
    final rpc = FakeRpc()
      ..on(
        'doc.list',
        (_) => page([_document(_first, 'ЗП-1'), _document(_second, 'ЗП-2')]),
      );
    final screen = await _pump(tester, rpc);
    final asked = rpc.lastParams('doc.list');
    expect(asked['org'], _org);
    expect(asked['types'], ['test.note']);
    expect(asked['limit'], 10);
    expect(asked['ascending'], false);

    final recent = screen.first(RecentDocumentsTableHarness.kind);
    expect(recent.table.row(0).hasText('ЗП-1'), isTrue);
    await recent.open(1);
    expect(screen.hasText('/documents/$_second'), isTrue);
  });

  testWidgets('the documents the user opened keep their order', (tester) async {
    final rpc = FakeRpc()
      ..on(
        'doc.list',
        (_) => page([_document(_first, 'ЗП-1'), _document(_second, 'ЗП-2')]),
      );
    final screen = await _pump(tester, rpc, ids: [_second, 'gone', _first]);
    expect(rpc.lastParams('doc.list')['ids'], [_second, 'gone', _first]);
    final table = screen.first(RecentDocumentsTableHarness.kind).table;
    expect(table.row(0).hasText('ЗП-2'), isTrue);
    expect(table.row(1).hasText('ЗП-1'), isTrue);
  });

  testWidgets('no documents yet', (tester) async {
    final rpc = FakeRpc()..on('doc.list', (_) => page([]));
    final screen = await _pump(tester, rpc);
    final table = screen.first(RecentDocumentsTableHarness.kind).table;
    expect(table.emptyText, 'Документів ще немає');
  });
}
