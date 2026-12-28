import 'package:material_ui/material_ui.dart' hide LoadingIndicator;

import '../../../../core/models/models.dart';

/// Request key for panel data: document id plus the editor revision, so that
/// panels reload after save/post/unpost.
typedef PanelKey = ({String id, int revision});

/// Tabs of the bottom panel of a document form. A register tab is the code
/// of the register (`stock`); the value is kept per document type in
/// `ui.prefs` (`docForm.panelTab.<docType>`).
abstract final class PanelTabs {
  /// «Дт/Кт»: the GL entries of the document.
  static const gl = 'gl';
  static const related = 'related';
  static const versions = 'versions';

  /// «Файли»: the files of the document and of its contract.
  static const files = 'files';
}

/// The document as the form has it, for the bottom panel.
@immutable
class PanelDoc {
  const PanelDoc({
    required this.type,
    required this.org,
    required this.date,
    this.id,
    this.isNew = false,
    this.posted = false,
    this.postable = true,
    this.dirty = false,
    this.revision = 0,
    this.version = 0,
    this.deletionMark = false,
    this.files = false,
  });

  /// Panel data of the form's current document.
  factory PanelDoc.of(
    Document doc,
    DocumentTypeMeta meta, {
    bool dirty = false,
    int revision = 0,
  }) => PanelDoc(
    type: doc.type,
    org: doc.org,
    date: doc.date,
    id: doc.id,
    isNew: doc.isNew,
    posted: doc.isPosted,
    postable: meta.postable,
    dirty: dirty,
    revision: revision,
    version: doc.version,
    deletionMark: doc.deletionMark,
    files: meta.attachments != null && !meta.system,
  );

  final String type;
  final String org;

  /// `YYYY-MM-DD`: the drill-down opens the reports for its month.
  final String date;
  final String? id;
  final bool isNew;
  final bool posted;
  final bool postable;

  /// The form has unsaved changes.
  final bool dirty;
  final int revision;

  /// The version the form holds (restoring checks it).
  final int version;
  final bool deletionMark;

  /// The type keeps files: the tab «Файли» (`attachments` of the type).
  final bool files;

  /// Key of the stored panel data; `null` for a document not saved yet.
  PanelKey? get key =>
      isNew || id == null ? null : (id: id!, revision: revision);

  /// Only a posted document has movements: no request for the others.
  PanelKey? get movementsKey => posted ? key : null;
}

/// The names of the tab of documents linked «на підставі»: the tab is
/// «Пов'язані документи», and its hint and the «⋮» entry are «Структура
/// підпорядкованості», as BAS calls it.
abstract final class RelatedTab {
  static const label = "Пов'язані документи";
  static const tooltip = 'Структура підпорядкованості';
}

/// Tab of the bottom panel: [id] as in [PanelTabs] or a register code.
@immutable
class PanelTab {
  const PanelTab(this.id, this.label, {this.count, this.tooltip});

  final String id;
  final String label;
  final int? count;

  /// What the tab is; shown on hover.
  final String? tooltip;

  String get text => count == null ? label : '$label ($count)';
}

/// The tabs for [doc] with the loaded movements [m] (`null` while loading or
/// without movements): «Дт/Кт», the registers the document moved, «Файли» for a
/// type that keeps files ([files], [fileCount] of them), «Пов'язані документи»
/// (the subordination structure) and «Версії».
List<PanelTab> panelTabs(
  DocMovements? m, {
  bool files = false,
  int? fileCount,
}) => [
  PanelTab(PanelTabs.gl, 'Дт/Кт', count: m?.gl.length),
  for (final r in m?.registers ?? const <RegisterMovements>[])
    if (r.rows.isNotEmpty) PanelTab(r.register, r.label, count: r.rows.length),
  if (files) PanelTab(PanelTabs.files, 'Файли', count: fileCount),
  const PanelTab(
    PanelTabs.related,
    RelatedTab.label,
    tooltip: RelatedTab.tooltip,
  ),
  const PanelTab(PanelTabs.versions, 'Версії'),
];

/// The tab to show: the stored [wanted] one when this document has it, else
/// «Дт/Кт»; a posted document without GL entries but with register
/// movements (personnel documents) opens on its first register.
String effectivePanelTab(
  String? wanted,
  DocMovements? m, {
  bool files = false,
}) {
  final tabs = panelTabs(m, files: files);
  final w = wanted ?? PanelTabs.gl;
  if (w != PanelTabs.gl && tabs.any((t) => t.id == w)) return w;
  if (m != null && m.gl.isEmpty) {
    for (final r in m.registers) {
      if (r.rows.isNotEmpty) return r.register;
    }
  }
  return PanelTabs.gl;
}
