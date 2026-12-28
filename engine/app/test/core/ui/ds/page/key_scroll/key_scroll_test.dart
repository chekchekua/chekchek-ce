// `DsKeyScroll`: a long text or a plain table is read with the keyboard.
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/ui/ds/ds.dart';

import '../../gallery_harness.dart';
import 'key_scroll_harness.dart';

void main() {
  testWidgets('Tab stops on it and the keys scroll it to the last line', (
    tester,
  ) async {
    final screen = await pumpComponent(
      tester,
      SizedBox(
        width: 300,
        height: 200,
        child: DsKeyScroll(
          label: 'Показники',
          builder: (controller) => SingleChildScrollView(
            controller: controller,
            child: Column(
              children: [for (var i = 0; i < 60; i++) Text('рядок $i')],
            ),
          ),
        ),
      ),
    );
    final text = screen.first(DsKeyScrollHarness.kind);
    expect(text.label, 'Показники');
    await text.keys.tab();
    expect(text.hasFocus, isTrue);
    await text.keys.arrowDown();
    expect(text.offset, DsKeyScroll.step);
    await text.pageDown();
    expect(text.offset, greaterThan(100));
    await text.end();
    expect(text.atEnd, isTrue);
    await text.pageUp();
    expect(text.atEnd, isFalse);
    await text.home();
    expect(text.offset, 0);
  });
}
