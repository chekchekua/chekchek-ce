// «Версії» of a document: who changed it and what, the comparison, the return to
// an older version, a version opened read-only.
import 'package:flutter_test/flutter_test.dart';

import '../../../../../harness_core/harness.dart';
import '../../../../../support/fixtures.dart';
import '../../../../../support/test_app.dart';
import '../../../../history/compare_dialog/compare_dialog_harness.dart';
import '../document_history_fixtures.dart';
import '../document_history_harness.dart';
import 'versions_view_harness.dart';

void main() {
  testWidgets('versions show the user and the changes; re-postings '
      'without changes are hidden until asked', (tester) async {
    final rpc = versionedRpc();
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final versions = await app.documentForm.openVersions();
    expect(app.screen, showsText('Користувач'));
    expect(app.screen, showsText('Олег Петренко', times: 2));
    expect(
      app.screen,
      showsText('Ціна; Товари: додано 1 рядок, змінено 1 рядок'),
    );
    expect(app.screen, hidesText('Перепроведено (без змін)'));
    expect(app.screen, hidesText('Система'));

    await versions.hideUnchanged.toggle();
    expect(app.screen, showsText('Перепроведено (без змін)'));
    expect(app.screen, showsText('Система'));
  });

  testWidgets('«Відновити» is disabled for the current version; compare and '
      'restore an older one', (tester) async {
    final rpc = versionedRpc()
      ..on(
        'doc.version.restore',
        (p) => {...invoiceJson(status: 'POSTED'), 'version': 6},
      );
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final versions = await app.documentForm.openVersions();

    // The newest (current) version is selected first.
    expect(versions.restoreButton.isEnabled, isFalse);

    await versions.selectVersion(
      'Ціна; Товари: додано 1 рядок, змінено 1 рядок',
    );
    expect(versions.restoreButton.isEnabled, isTrue);

    await versions.compareWithCurrent();
    final compare = app.screen.compareDialog;
    expect(compare, isShown);
    expect(rpc.lastParams('doc.version.diff'), {'id': invoiceId, 'from': 2});
    expect(app.screen, showsText('ТОВ «Бета»'));
    await compare.closeCompare();

    await versions.restore();
    final confirm = app.screen.restoreDialog;
    expect(confirm, isShown);
    expect(app.screen, showsTextContaining('нову версію 6'));
    expect(app.screen, showsTextContaining('перепроведено'));
    await confirm.confirm();
    expect(rpc.lastParams('doc.version.restore'), {
      'id': invoiceId,
      'version': 2,
      'expectedVersion': 5,
    });
    expect(app.screen, showsTextContaining('нова версія 6'));
  });

  testWidgets('a version opens read-only with «Що змінилося»', (tester) async {
    final rpc = versionedRpc();
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final versions = await app.documentForm.openVersions();
    await versions.selectVersion(
      'Ціна; Товари: додано 1 рядок, змінено 1 рядок',
    );
    await app.screen.keys.enter();
    final snapshot = app.screen.first(VersionSnapshotDialogHarness.kind);
    expect(snapshot, isShown);
    expect(app.screen, showsTextContaining('Олег Петренко (лише перегляд)'));
    await snapshot.showDiff();
    expect(rpc.lastParams('doc.version.diff'), {
      'id': invoiceId,
      'from': 1,
      'to': 2,
    });
    expect(app.screen, showsText('Ціна: 600,00 → 650,00'));
  });
}
