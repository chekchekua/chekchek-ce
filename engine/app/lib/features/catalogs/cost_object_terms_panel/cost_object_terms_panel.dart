import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../../core/format/formatters.dart';
import '../../../core/models/models.dart';
import '../../../core/providers.dart';
import '../../../core/server_permits.dart';
import '../../../core/ui/actions/action_buttons/action_buttons.dart';
import '../../../core/ui/actions/action_host/action_host.dart';
import '../../../core/ui/actions/action_menu/action_menu.dart';
import '../../../core/ui/actions/app_action.dart';
import '../../../core/ui/actions/app_commands.dart';
import '../../../core/ui/async_view/async_view.dart';
import '../../../core/ui/dense_table/dense_table.dart';
import '../../../core/ui/ds/ds.dart';
import '../cost_object_term_dialog/cost_object_term_dialog.dart';
import '../cost_object_terms_api.dart';

/// «Дохід і витрати договору» in the card of a cost object: the price of the
/// contract, the way its revenue is recognized and the expected total costs,
/// each from its date. The closing takes them; without a method the revenue
/// comes with the acts only. Ins — a new record, Enter / F2 — change the
/// selected one.
class CostObjectTermsPanel extends ConsumerStatefulWidget {
  const CostObjectTermsPanel({
    super.key,
    required this.org,
    required this.object,
  });

  final String org;
  final String object;

  @override
  ConsumerState<CostObjectTermsPanel> createState() =>
      _CostObjectTermsPanelState();
}

class _CostObjectTermsPanelState extends ConsumerState<CostObjectTermsPanel> {
  final _host = GlobalKey<ActionHostState>();

  /// The selected record (the last one until the selection moves).
  int? _selected;

  /// The records currently shown in the table.
  List<CostObjectTerm> _rows = const [];

  ({String org, String object}) get _key =>
      (org: widget.org, object: widget.object);

  CostObjectTerm? get _current => _rows.isEmpty
      ? null
      : _rows[(_selected ?? _rows.length - 1).clamp(0, _rows.length - 1)];

  Future<String?> _edit([CostObjectTerm? record]) async {
    final today =
        ref.read(systemInfoProvider).value?.today ??
        DateTime.now().toIso8601String().substring(0, 10);
    final saved = await showCostObjectTermDialog(
      context,
      org: widget.org,
      object: widget.object,
      today: today,
      record: record,
    );
    if (saved && mounted) ref.invalidate(costObjectTermsProvider(_key));
    return null;
  }

  /// All three methods need the right of the card, so one of them answers for
  /// all.
  List<AppAction> _actions() {
    final write = methodPermit(ref, costObjectPriceSetMethod);
    return [
      AppAction(
        id: 'create',
        label: 'Новий запис',
        icon: Icons.add,
        shortcut: AppCommands.create,
        enabled: write.isAllowed,
        disabledReason: write.reason,
        run: _edit,
      ),
      AppAction(
        id: 'open',
        label: 'Змінити запис',
        shortcut: AppCommands.open,
        enabled: write.isAllowed && _rows.isNotEmpty,
        disabledReason: write.reason ?? 'Записів немає',
        run: () => _edit(_current),
      ),
    ];
  }

  static String _emptyText(BuildContext context) {
    const none =
        'Записів немає: дохід визнають за актами, ціни договору немає.';
    return AppCommands.byInput(
      context,
      keys: '$none ${AppCommands.createKey} — новий запис.',
      touch: '$none Кнопка «Новий запис» — новий запис.',
    );
  }

  /// The value of [t]: the amount, or the label of the method with the price of
  /// an hour.
  static String _valueOf(CostObjectTerm t, FieldMeta? method) {
    if (t.kind != CostObjectTermKind.method) {
      return switch (t.amount) {
        final String a => Fmt.amount(a),
        null => 'ціни немає',
      };
    }
    final label =
        method?.enumValues
            .where((v) => v.value == t.method)
            .firstOrNull
            ?.label ??
        t.method ??
        '';
    return switch (t.hourPrice) {
      final String p => '$label, ${Fmt.amount(p)} за годину',
      null => label,
    };
  }

  @override
  Widget build(BuildContext context) {
    final terms = ref.watch(costObjectTermsProvider(_key));
    final method = ref.watch(costObjectMethodFieldProvider).value;
    _rows = terms.value ?? const [];
    return ActionHost(
      key: _host,
      actions: _actions(),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          const Padding(
            padding: EdgeInsets.symmetric(
              horizontal: DsSpace.lg,
              vertical: DsSpace.xs,
            ),
            child: Row(
              children: [
                Spacer(),
                ActionButtons(only: ['create']),
                ActionMoreButton(),
              ],
            ),
          ),
          Expanded(
            child: AsyncView<List<CostObjectTerm>>(
              value: terms,
              onRetry: () => ref.invalidate(costObjectTermsProvider(_key)),
              data: (list) => DenseTable<CostObjectTerm>(
                key: const Key('cost-object-terms'),
                rows: list,
                sortPrefsId: 'analyticObject.terms',
                rowKey: (t) => '${t.kind.name}:${t.validFrom}',
                initialSelected: list.isEmpty ? 0 : list.length - 1,
                emptyText: _emptyText(context),
                onSelectionChanged: (i, _) => setState(() => _selected = i),
                onActivate: (i, _) {
                  setState(() => _selected = i);
                  unawaited(_host.currentState?.run('open'));
                },
                columns: [
                  GridColumn(
                    id: 'validFrom',
                    role: ColumnRole.date,
                    label: 'Діє з',
                    value: (t) => Fmt.date(t.validFrom),
                    sortValue: (t) => t.validFrom,
                  ),
                  GridColumn(
                    id: 'kind',
                    role: ColumnRole.name,
                    label: 'Що задано',
                    value: (t) => t.kind.label,
                  ),
                  GridColumn(
                    id: 'value',
                    role: ColumnRole.name,
                    label: 'Значення',
                    value: (t) => _valueOf(t, method),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}
