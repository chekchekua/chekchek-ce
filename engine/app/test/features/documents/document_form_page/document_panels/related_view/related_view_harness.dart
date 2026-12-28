// Drives «Пов'язані документи» of the panel of a document: the subordination
// tree, or the empty tab with «Створити на підставі…».
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:oblik/features/documents/document_form_page/document_panels/related_view/related_view.dart';

import '../../../../../core/ui/tree_table/tree_table_harness.dart';
import '../../../../../harness_core/harness.dart';

class RelatedViewHarness extends Harness {
  RelatedViewHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<RelatedViewHarness>(
    "пов'язані документи",
    _is,
    RelatedViewHarness.new,
  );

  static bool _is(Widget w) => w is RelatedView;

  /// The subordination tree (`related-tree`).
  TreeTableHarness get tree =>
      byKey(TreeTableHarness.kind, const Key('related-tree'));

  /// The documents, top to bottom («Надходження на банківський рахунок
  /// НБ-000004 від 20.03.2026»).
  List<String> get lines => tree.rows;

  /// Opens the document [line] (a double click, as Enter).
  Future<void> open(String line) => tree.open(line);

  /// Ins on the row under the cursor: the menu of «Створити на підставі…» of
  /// its document.
  Future<MenuHarness> insert() async {
    await tree.press(LogicalKeyboardKey.insert);
    return MenuHarness(tester);
  }

  /// «Створити на підставі…» of the empty tab.
  EntryMenuButtonHarness get basedOnButton =>
      byKey(EntryMenuButtonHarness.kind, const Key('related-based-on'));
}
