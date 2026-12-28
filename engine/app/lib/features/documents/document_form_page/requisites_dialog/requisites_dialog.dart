import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../../../core/format/formatters.dart';
import '../../../../core/models/models.dart';
import '../../../../core/providers.dart';
import '../../../../core/ui/actions/action_buttons/action_buttons.dart';
import '../../../../core/ui/actions/action_host/action_host.dart';
import '../../../../core/ui/actions/app_action.dart';
import '../../../../core/ui/actions/app_commands.dart';
import '../../../../core/ui/app_dialog/app_dialog.dart';
import '../../../../core/ui/async_view/async_view.dart';
import '../../../../core/ui/ds/ds.dart';
import '../../../../core/ui/error_view/error_view.dart';

final _requisitesProvider = FutureProvider.autoDispose
    .family<DocumentRequisites, String>(
      (ref, id) => ref.watch(apiProvider).docRequisites(id),
    );

/// «Реквізити сторін» of the stored document [id]: when it took the names, the
/// codes and the signatories from the cards, what the cards have different now
/// and the earlier refreshes. «Оновити реквізити з карток» makes it print with
/// the cards now ([canRefresh]: the right to change the document) and returns
/// the document; the document and its entries do not change.
Future<Document?> showRequisitesDialog(
  BuildContext context, {
  required String id,
  required bool canRefresh,
}) => showAppDialog<Document>(
  context,
  builder: (_) => _RequisitesDialog(id: id, canRefresh: canRefresh),
);

class _RequisitesDialog extends ConsumerStatefulWidget {
  const _RequisitesDialog({required this.id, required this.canRefresh});

  final String id;
  final bool canRefresh;

  @override
  ConsumerState<_RequisitesDialog> createState() => _RequisitesDialogState();
}

class _RequisitesDialogState extends ConsumerState<_RequisitesDialog> {
  /// The error of `doc.requisites.refresh`.
  Object? _banner;

  Future<String?> _refresh() async {
    setState(() => _banner = null);
    try {
      final saved = await ref.read(apiProvider).docRequisitesRefresh(widget.id);
      if (mounted) Navigator.of(context).pop(saved);
    } on Object catch (e) {
      if (mounted) setState(() => _banner = e);
    }
    return null;
  }

  @override
  Widget build(BuildContext context) {
    final value = ref.watch(_requisitesProvider(widget.id));
    final changed = value.value?.changes.isNotEmpty ?? false;
    final fixed = value.value?.fixed ?? false;
    final canRefresh = changed && !fixed && widget.canRefresh;
    return ActionHost(
      actions: [
        if (canRefresh)
          AppAction(
            id: 'refreshRequisites',
            label: 'Оновити реквізити з карток',
            shortcut: AppCommands.submit,
            primary: true,
            run: _refresh,
          ),
      ],
      child: _dialog(value, canRefresh: canRefresh),
    );
  }

  Widget _dialog(
    AsyncValue<DocumentRequisites> value, {
    required bool canRefresh,
  }) {
    return AppDialog(
      key: const Key('requisites-dialog'),
      title: 'Реквізити сторін',
      dismiss: DialogDismiss.close,
      primary: canRefresh
          ? const DialogPrimary.hostActions(buttons: ActionButtons())
          : null,
      child: AsyncView<DocumentRequisites>(
        value: value,
        compact: true,
        onRetry: () => ref.invalidate(_requisitesProvider(widget.id)),
        data: (r) => Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (_banner case final e?) ...[
              ErrorBanner(
                error: e,
                onClose: () => setState(() => _banner = null),
              ),
              const SizedBox(height: DsSpace.lg),
            ],
            Text(_origin(r), key: const Key('requisites-origin')),
            for (final c in r.madeLater)
              _note(
                'Картку «${c.cardName}» записано ${Fmt.date(c.madeOn)}, '
                'пізніше за дату документа: перевірте, чи ці реквізити діяли '
                'на дату документа.',
              ),
            if (r.changes.isNotEmpty)
              ..._table('Змінилося в картках', const (
                'У документі',
                'У картці',
              ), r.changes),
            if (r.filled.isNotEmpty)
              ..._table('Не було в картці, друкується з неї тепер', const (
                'У документі',
                'У картці',
              ), r.filled),
            for (final h in r.history.reversed)
              ..._table(
                'Оновлено ${Fmt.dateTime(h.at)}, ${h.userName ?? 'Система'}',
                const ('Було', 'Стало'),
                h.changes,
              ),
          ],
        ),
      ),
    );
  }

  /// Where the requisites of the document come from.
  static String _origin(DocumentRequisites r) {
    if (r.fixed) {
      const kept =
          'Документ подано, тому він друкується з реквізитами, з якими його '
          'подано, а не з карток.';
      return r.changes.isEmpty
          ? '$kept У картках вони такі самі.'
          : '$kept Помилку в них виправляють новим документом, а не карткою.';
    }
    final at = r.takenAt;
    if (at == null) {
      return 'Документ друкується з реквізитами з карток на зараз.';
    }
    final from =
        'Назви, коди й підписантів документ узяв з карток '
        '${Fmt.dateTime(at)} і друкується з ними.';
    return r.changes.isEmpty
        ? '$from У картках вони такі самі.'
        : '$from Щоб друкувати з новими, оновіть реквізити: сам документ і '
              'проводки не зміняться, а попередні реквізити лишаться в історії.';
  }

  static Widget _note(String text) => Padding(
    padding: const EdgeInsets.only(top: DsSpace.sm),
    child: Text(text),
  );

  static List<Widget> _table(
    String title,
    (String, String) columns,
    List<RequisiteChange> changes,
  ) => [
    const SizedBox(height: DsSpace.lg),
    SectionTitle.minor(title),
    const SizedBox(height: DsSpace.xs),
    SimpleTable(
      columns: [
        const SimpleColumn('Картка', width: FlexColumnWidth(2)),
        const SimpleColumn('Реквізит', width: FlexColumnWidth(2)),
        SimpleColumn(columns.$1, width: const FlexColumnWidth(3)),
        SimpleColumn(columns.$2, width: const FlexColumnWidth(3)),
      ],
      rows: [
        for (final c in changes)
          [
            SimpleCell(c.cardName),
            SimpleCell(c.label),
            SimpleCell(c.printed.isEmpty ? '—' : c.printed),
            SimpleCell(c.current.isEmpty ? '—' : c.current, emphasis: true),
          ],
      ],
    ),
  ];
}
