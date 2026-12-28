// A press on a cell takes the keyboard into the table (`takeKeyboard`): the
// cell that the click has made current gets what is typed next. The keyboard
// stands in a text field beside the table first, because such a field gives it
// up on the same press. Every grid of the client: a matrix, a table part of a
// document, a list.
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/routes.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fixtures.dart';
import '../../../support/test_app.dart';
import '../../../support/test_editors_page.dart';
import '../../../support/test_modules.dart';

const _day = '2026-02-03';

void main() {
  final desktop = TargetPlatformVariant.only(TargetPlatform.linux);

  Future<TestApp> open(WidgetTester tester, String location) {
    testEditorValues.clear();
    testMatrixRows = testMatrixInitialRows;
    return pumpApp(
      tester,
      standardRpc()..onValue('doc.get', invoiceJson()),
      location: location,
      modules: [...testClientModules, testEditorsModule],
    );
  }

  testWidgets('a matrix: from a field to a cell with one click, then «8»', (
    tester,
  ) async {
    final app = await open(tester, testEditorsLocation);
    final matrix = app.screen.first(MatrixGridHarness.kind);
    await app.screen.field('day').focus();

    await matrix.cell(testMatrixCounterparty, _day).click();
    await matrix.keys.typeKeys('8');

    expect(matrix.currentCell, (testMatrixCounterparty, _day));
    expect(matrix.isEditing, isTrue);
    expect(matrix.cellInput.text, '8');
  }, variant: desktop);

  testWidgets('a matrix: the arrows move from the clicked cell', (
    tester,
  ) async {
    final app = await open(tester, testEditorsLocation);
    final matrix = app.screen.first(MatrixGridHarness.kind);
    await app.screen.field('memo').focus();

    await matrix.cell(testMatrixCounterparty, _day).click();
    await matrix.keys.press(LogicalKeyboardKey.arrowRight);

    expect(matrix.currentCell, (testMatrixCounterparty, '2026-02-04'));
  }, variant: desktop);

  testWidgets('a table part: from a field of the header to a cell, then «7»', (
    tester,
  ) async {
    final app = await open(tester, '/documents/$invoiceId');
    final goods = app.documentForm.table('goods');
    await app.documentForm.field('date').focus();

    await goods.cell(0, 'qty').click();
    await goods.keys.typeKeys('7');

    expect(goods.isEditing, isTrue);
    expect(goods.editorText, '7');
  }, variant: desktop);

  testWidgets('a list: from its search to a row, then ↓', (tester) async {
    final app = await open(tester, AppRoutes.catalog('counterparty'));
    final list = app.catalogList;
    await list.searchField.focus();

    await list.table.row(0).click();

    expect(list.tableHasPrimaryFocus, isTrue);
  }, variant: desktop);
}
