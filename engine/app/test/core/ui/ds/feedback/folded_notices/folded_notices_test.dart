// `FoldedNotices`: the notices over a table do not take the screen from it.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/models/server_notice.dart';
import 'package:oblik/core/ui/ds/ds.dart';

import '../../../../../harness_core/harness.dart';
import '../../gallery_harness.dart';
import 'folded_notices_harness.dart';

Future<FoldedNoticesHarness> _pump(
  WidgetTester tester,
  List<String> messages,
) async {
  final screen = await pumpComponent(
    tester,
    FoldedNotices([
      for (final m in messages) ServerNotice(message: m),
    ], noticesKey: 'notes'),
  );
  return screen.first(FoldedNoticesHarness.kind);
}

void main() {
  testWidgets('of many notices the first is shown with «Ще N»', (tester) async {
    final notices = await _pump(tester, ['ПН 1', 'ПН 2', 'ПН 3']);
    expect(notices.messages, ['ПН 1']);
    expect(notices.more.label, 'Ще 2');
    await notices.more.tap();
    expect(notices.messages, ['ПН 1', 'ПН 2', 'ПН 3']);
  });

  testWidgets('a repeated notice is said once; two are shown whole', (
    tester,
  ) async {
    final notices = await _pump(tester, ['ПН 1', 'ПН 1', 'ПН 2']);
    expect(notices.messages, ['ПН 1 (×2)', 'ПН 2']);
    expect(notices.more, isNotShown);
  });
}
