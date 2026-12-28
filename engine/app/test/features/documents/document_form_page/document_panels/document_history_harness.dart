// The history parts of a document form: the versions tab of the postings
// panel and the strip «Цей документ змінено: …».
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import '../../../../harness_core/harness.dart';
import '../../../history/version_history_table_harness.dart';
import 'versions_view/versions_view_harness.dart';

extension DocumentHistory on DocumentFormHarness {
  /// «⋮» → the panel → «Версії»: the versions of the document.
  Future<VersionHistoryTableHarness> openVersions() async {
    await openPanel('movements');
    await panels.showVersions();
    return versions;
  }

  VersionHistoryTableHarness get versions =>
      first(VersionsViewHarness.kind).table;

  /// «Цей документ змінено: …» (`doc-stale-note`).
  NoticeBannerHarness get staleNote =>
      byKey(NoticeBannerHarness.kind, const Key('doc-stale-note'));

  /// «Порівняти» of the strip.
  ButtonHarness get staleCompareButton =>
      button(const Key('doc-stale-compare'));
}
