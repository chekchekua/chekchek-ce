import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/ui/ds/ds.dart';

import '../../../../../harness_core/harness.dart';

/// Drives `DsKeyScroll`: a text or a plain table scrolled with the keyboard.
class DsKeyScrollHarness extends Harness {
  DsKeyScrollHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<DsKeyScrollHarness>(
    'прокрутка з клавіатури',
    _isScroll,
    DsKeyScrollHarness.new,
  );

  static bool _isScroll(Widget w) => w is DsKeyScroll;

  String get label => widgetAs<DsKeyScroll>().label;

  ScrollPosition get _position => tester
      .state<ScrollableState>(inside(find.byType(Scrollable)).first)
      .position;

  /// How far it is scrolled.
  double get offset => _position.pixels;

  /// Whether its last line is in sight.
  bool get atEnd => _position.pixels >= _position.maxScrollExtent;

  Future<void> pageDown() => keys.press(LogicalKeyboardKey.pageDown);
  Future<void> pageUp() => keys.press(LogicalKeyboardKey.pageUp);
  Future<void> home() => keys.press(LogicalKeyboardKey.home);
  Future<void> end() => keys.press(LogicalKeyboardKey.end);
}
