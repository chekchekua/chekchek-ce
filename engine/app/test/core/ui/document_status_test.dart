import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/models/models.dart';
import 'package:oblik/core/theme/app_theme.dart';
import 'package:oblik/core/ui/document_status.dart';
import 'package:oblik/core/ui/ds/ds.dart';

import '../../harness_core/harness.dart';
import 'document_status_harness.dart';

Document _posted({
  List<Map<String, Object>> warnings = const [],
  List<Map<String, String>> notices = const [],
}) => Document.fromJson({
  'id': '0192f000-0000-7000-8000-0000000000f1',
  'type': 'trade.purchase_receipt',
  'org': '0192f000-0000-7000-8000-000000000001',
  'number': 'НТ-000001',
  'date': '2026-12-03',
  'status': 'POSTED',
  'version': 2,
  'header': <String, Object?>{},
  'tables': <String, Object?>{},
  'totals': <String, String>{},
  'warnings': warnings,
  'choiceNotices': notices,
});

void main() {
  testWidgets('a deletion mark is shown instead of the state', (tester) async {
    await tester.pumpWidget(
      MaterialApp(
        theme: AppTheme.of(),
        home: const Column(
          children: [
            DocStatusBadge(status: DocStatus.posted),
            DocStatusBadge(status: DocStatus.posted, deletionMark: true),
          ],
        ),
      ),
    );
    final [posted, marked] = ScreenHarness(tester)
        .all(DocStatusBadgeHarness.kind);
    expect(posted.label, 'Проведено');
    expect(posted.tone, StatusTone.success);
    expect(posted.hasText('Проведено'), isTrue);
    expect(marked.label, deletionMarkLabel);
    expect(marked.tone, StatusTone.error);
    expect(marked.hasText(deletionMarkLabel), isTrue);
  });

  test('a posted document without remarks: «Документ проведено»', () {
    expect(postedMessage(_posted()), 'Документ проведено');
  });

  test('warnings of the posted document follow the outcome', () {
    final doc = _posted(
      warnings: [
        {'field': '', 'message': 'Використано 94,14 % ліміту'},
      ],
    );
    expect(
      postedMessage(doc),
      'Документ проведено з попередженням: Використано 94,14 % ліміту',
    );
  });

  test('a warning of the posted document says why and what to do', () {
    final doc = _posted(
      warnings: [
        {
          'field': '',
          'message': 'Використано 94,14 % ліміту',
          'code': 'tax.single_tax_limit_near',
          'cause': 'Ліміт доходу 3 групи на рік',
          'fix': {'how': 'Стежте за доходом до кінця року'},
        },
      ],
    );
    expect(
      postedMessage(doc),
      'Документ проведено з попередженням: Використано 94,14 % ліміту. '
      'Ліміт доходу 3 групи на рік. Стежте за доходом до кінця року.',
    );
  });

  // Ctrl+Enter posts and closes the form, so what the posting filled in itself
  // (the «Основний договір» it created, an advance under another contract) goes
  // with the outcome, or nobody sees it.
  test('fields the posting filled itself follow the outcome, each once', () {
    const created =
        'Договір не вказано — для ТОВ «Солодкий світ» створено '
        '«Основний договір з постачальником»';
    const advance =
        'У ТОВ «Солодкий світ» за договором «Договір закупівлі № З-1» — '
        'аванс 6 000,00 грн';
    final doc = _posted(
      notices: [
        {'field': 'contract', 'message': created},
        {'field': 'contract', 'message': advance},
        {'field': 'contract', 'message': advance},
      ],
    );
    expect(postedMessage(doc), 'Документ проведено\n$created\n$advance');
  });
}
