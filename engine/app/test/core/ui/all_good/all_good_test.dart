// Tests `AllGood`: it says its text, whole on a narrow panel.
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/theme/app_theme.dart';
import 'package:oblik/core/ui/all_good/all_good.dart';

import '../../../harness_core/harness.dart';
import 'all_good_harness.dart';

void main() {
  testWidgets('the text wraps inside the panel', (tester) async {
    const text = 'Усі документи періоду проведено';
    await tester.pumpWidget(
      MaterialApp(
        theme: AppTheme.of(),
        home: const Scaffold(
          body: Align(
            alignment: Alignment.topLeft,
            child: SizedBox(width: 120, child: AllGood(text: text)),
          ),
        ),
      ),
    );
    final line = ScreenHarness(tester).first(AllGoodHarness.kind);
    expect(line.hasText(text), isTrue);
    expect(line.size.width, 120);
  });
}
