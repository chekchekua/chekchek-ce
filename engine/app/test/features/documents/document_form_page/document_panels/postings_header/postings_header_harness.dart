// Drives the strip over the panel of a document: its tabs, the summary of the
// entries and «Згорнути / Розгорнути».
import 'package:flutter/widgets.dart';
import 'package:oblik/features/documents/document_form_page/document_panels/postings_header/postings_header.dart';

import '../../../../../harness_core/harness.dart';

class PostingsHeaderHarness extends Harness {
  PostingsHeaderHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<PostingsHeaderHarness>(
    'смуга панелі проводок',
    _is,
    PostingsHeaderHarness.new,
  );

  static bool _is(Widget w) => w is PostingsHeader;

  /// The tabs of the panel.
  AppTabBarHarness get tabs =>
      byKey(AppTabBarHarness.kind, const Key('postings-header'));

  /// «Проводок: 2 · Сума: …».
  String get summary =>
      byKey(WidgetHarness.kind, const Key('postings-summary')).value;

  /// «Згорнути / Розгорнути панель».
  Future<void> toggle() =>
      byKey(ToolbarIconButtonHarness.kind, const Key('postings-toggle')).tap();
}
