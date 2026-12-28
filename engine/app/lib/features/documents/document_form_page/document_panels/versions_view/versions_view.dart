import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart' hide LoadingIndicator;

import '../../../../../core/format/formatters.dart';
import '../../../../../core/models/models.dart';
import '../../../../../core/providers.dart';
import '../../../../../core/ui/app_dialog/app_dialog.dart';
import '../../../../../core/ui/async_view/async_view.dart';
import '../../../../../core/ui/catalog_columns.dart' show roleOfField;
import '../../../../../core/ui/data_display.dart';
import '../../../../../core/ui/dense_table/dense_table.dart';
import '../../../../../core/ui/ds/ds.dart';
import '../../../../../core/ui/error_view/error_view.dart';
import '../../../../../core/routes.dart';
import '../../../../history/compare_dialog/compare_dialog.dart';
import '../../../../history/diff_view.dart';
import '../../../../history/history_api.dart';
import '../../../../history/version_history_table.dart';
import '../../../document_totals.dart';
import '../panel_data.dart';
import '../panel_doc.dart';
import '../panel_message.dart';

/// «Історія версій»: the versions with their authors and changes. A version
/// opens read-only with «Що змінилося» and can be compared with the current or
/// another one; «Відновити цю версію…» makes a new version with its content.
class VersionsView extends ConsumerWidget {
  const VersionsView({
    super.key,
    required this.panelKey,
    this.doc,
    this.onRestored,
  });

  final PanelKey panelKey;

  /// The document in the form (the current version, unsaved changes).
  final PanelDoc? doc;
  final ValueChanged<Document>? onRestored;

  /// `ui.prefs` key of «Приховати перепроведення без змін».
  static const hidePrefKey = 'docForm.versions.hideUnchanged';

  Future<void> _restore(
    BuildContext context,
    WidgetRef ref,
    HistoryVersion v,
    int current,
  ) async {
    final ok = await confirmRestoreVersion(
      context,
      version: v,
      nextVersion: current + 1,
      reposts: doc?.posted ?? false,
    );
    if (!ok || !context.mounted) return;
    try {
      final restored = await ref
          .read(historyApiProvider)
          .docRestoreVersion(
            panelKey.id,
            version: v.version,
            expectedVersion: current,
          );
      onRestored?.call(restored);
      if (!context.mounted) return;
      ref.invalidate(docVersionsProvider(panelKey));
      showSnack(
        context,
        'Відновлено вміст версії ${v.version}: нова версія '
        '${restored.version}',
      );
    } on Object catch (e) {
      if (context.mounted) showErrorSnack(context, e);
    }
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final value = ref.watch(docVersionsProvider(panelKey));
    final d = doc;
    final meta = d == null
        ? null
        : ref.watch(documentTypeProvider(d.type)).value;
    String tableLabel(String code) =>
        meta?.tables.where((t) => t.name == code).firstOrNull?.label ?? code;
    return AsyncView<List<DocVersion>>(
      value: value,
      compact: true,
      onRetry: () => ref.invalidate(docVersionsProvider(panelKey)),
      data: (list) {
        final versions = [for (final v in list) HistoryVersion.fromDoc(v)];
        final latest = versions.fold<int>(
          0,
          (m, v) => v.version > m ? v.version : m,
        );
        final current = d != null && d.version > 0 ? d.version : latest;
        return VersionHistoryTable(
          versions: versions,
          currentVersion: current,
          showStatus: true,
          hidePrefKey: hidePrefKey,
          tableLabel: tableLabel,
          onOpen: (v) => showAppDialog<void>(
            context,
            builder: (_) => VersionSnapshotDialog(
              docId: panelKey.id,
              version: v.version,
              info: v,
            ),
          ),
          onCompare: (from, to) => showAppDialog<void>(
            context,
            builder: (_) => VersionCompareDialog(
              title: to == null
                  ? 'Версія ${from.version} і поточна версія $current'
                  : 'Версії ${from.version} і $to',
              tabs: [
                CompareTab(
                  label: 'Зміни',
                  load: () => ref
                      .read(historyApiProvider)
                      .docDiff(panelKey.id, from: from.version, to: to),
                ),
              ],
            ),
          ),
          onRestore: onRestored == null && d == null
              ? null
              : (v) => _restore(context, ref, v, current),
          restoreBlocked: (_) => d == null
              ? null
              : d.dirty
              ? 'Спершу запишіть або скасуйте зміни'
              : d.deletionMark
              ? 'Спершу зніміть позначку на вилучення'
              : null,
          // Pushed over the form, so «←» in «Журнал змін» returns to it.
          onJournal: () => unawaited(
            context.push<Object?>(
              AppRoutes.auditJournal(
                entity: AuditEntity.document.wire,
                entityId: panelKey.id,
              ),
            ),
          ),
        );
      },
    );
  }
}

final _versionSnapshotProvider = FutureProvider.autoDispose
    .family<Document, ({String id, int version})>(
      (ref, key) => ref.watch(apiProvider).docVersion(key.id, key.version),
    );

/// A saved version, read-only: «Вміст» and «Що змінилося» against the
/// previous version.
class VersionSnapshotDialog extends ConsumerWidget {
  const VersionSnapshotDialog({
    super.key,
    required this.docId,
    required this.version,
    this.info,
  });

  final String docId;
  final int version;

  /// The history row (author, time) for the title.
  final HistoryVersion? info;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final key = (id: docId, version: version);
    final snapshot = ref.watch(_versionSnapshotProvider(key));
    final i = info;
    final title = i == null
        ? 'Версія $version (лише перегляд)'
        : 'Версія $version від ${Fmt.dateTime(i.changedAt)} — '
              '${i.userName} (лише перегляд)';
    return AppTabController(
      length: 2,
      child: AppDialog(
        key: const Key('version-snapshot'),
        title: title,
        size: DialogSize.large,
        dismiss: DialogDismiss.close,
        closeButton: true,
        scrollable: false,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            const AppTabBar(
              tabs: [
                AppTab('Вміст', key: Key('snapshot-tab-content')),
                AppTab('Що змінилося', key: Key('snapshot-tab-diff')),
              ],
            ),
            Expanded(
              child: AppTabView(
                children: [
                  snapshot.when(
                    loading: () => const LoadingIndicator(),
                    error: (e, _) => ErrorPanel(
                      error: e,
                      onRetry: () =>
                          ref.invalidate(_versionSnapshotProvider(key)),
                    ),
                    data: (doc) => _SnapshotBody(doc: doc),
                  ),
                  version <= 1
                      ? const PanelMessage(
                          key: Key('snapshot-first'),
                          text:
                              'Перша версія документа: порівнювати нема з чим',
                        )
                      : _SnapshotDiff(docId: docId, version: version),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

final _snapshotDiffProvider = FutureProvider.autoDispose
    .family<DiffResult, ({String id, int version})>(
      (ref, key) => ref
          .watch(historyApiProvider)
          .docDiff(key.id, from: key.version - 1, to: key.version),
    );

/// «Що змінилося»: the diff of version N − 1 → N.
class _SnapshotDiff extends ConsumerWidget {
  const _SnapshotDiff({required this.docId, required this.version});

  final String docId;
  final int version;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final key = (id: docId, version: version);
    return AsyncView<DiffResult>(
      value: ref.watch(_snapshotDiffProvider(key)),
      onRetry: () => ref.invalidate(_snapshotDiffProvider(key)),
      data: (diff) => DiffView(diff: diff),
    );
  }
}

class _SnapshotBody extends ConsumerWidget {
  const _SnapshotBody({required this.doc});

  final Document doc;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final meta = ref.watch(documentTypeProvider(doc.type)).value;
    final headerFields = meta?.fields ?? const <FieldMeta>[];
    return ListView(
      children: [
        KeyValueList(
          layout: KeyValueLayout.wrap,
          items: [
            KeyValue(DocNumber.label, doc.number ?? '—'),
            KeyValue('Дата', Fmt.date(doc.date)),
            KeyValue('Стан', doc.status.label),
            for (final f in headerFields)
              KeyValue(f.label, displayFieldValue(f, doc.header)),
            if (doc.comment.isNotEmpty) KeyValue('Коментар', doc.comment),
          ],
        ),
        for (final t in meta?.tables ?? const <TableMeta>[]) ...[
          const SizedBox(height: 16),
          Text(t.label, style: SectionTitle.styleOf(context, minor: true)),
          const SizedBox(height: 4),
          DenseTable<Map<String, Object?>>(
            semanticsId: 'version.${t.name}',
            rows: doc.rows(t.name),
            maxVisibleRows: doc.rows(t.name).length,
            columns: [
              for (final f in t.fields)
                GridColumn(
                  id: f.name,
                  role: roleOfField(f),
                  label: f.label,
                  value: (r) => displayFieldValue(f, r),
                  // The amount of a row on its card, as the table part of
                  // the form shows it: the last amount, not the last number.
                  card: f == _lastAmountOf(t.fields)
                      ? RowCardPlace.amount
                      : null,
                ),
            ],
          ),
        ],
        if (doc.totals.isNotEmpty) ...[
          const SizedBox(height: 12),
          KeyValueList(
            layout: KeyValueLayout.wrap,
            items: [
              for (final t in documentTotals(doc, meta: meta))
                KeyValue(t.label, t.text),
            ],
          ),
        ],
      ],
    );
  }
}

/// The field that a collapsed card of a row of [fields] shows as its amount:
/// the last amount (`FieldKind.amount`), as on the cards of the form's table
/// part ([RowCardSpec.of]), not the last number (a rate, a quantity).
FieldMeta? _lastAmountOf(List<FieldMeta> fields) =>
    fields.where((f) => f.kind == FieldKind.amount).lastOrNull;
