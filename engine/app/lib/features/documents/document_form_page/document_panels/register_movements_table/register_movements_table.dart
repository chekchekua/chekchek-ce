import 'dart:async';

import 'package:material_ui/material_ui.dart' hide LoadingIndicator;

import '../../../../../core/format/formatters.dart';
import '../../../../../core/models/models.dart';
import '../../../../../core/ui/app_dialog/app_dialog.dart';
import '../../../../../core/ui/column_policy.dart';
import '../../../../../core/ui/dense_table/dense_table.dart';
import '../../../../../core/ui/ds/ds.dart';
import '../../../../../core/routes.dart';
import '../panel_links.dart';

/// A rate in basis points as a percent: `2000` → «20 %», `700` → «7 %», `1250`
/// → «12,5 %» («Ставка, б.п. 2000»).
String basisPointsText(Object? value) {
  final bp = int.tryParse('${value ?? ''}');
  if (bp == null) return value?.toString() ?? '';
  final whole = bp ~/ 100;
  final rest = (bp % 100).abs();
  if (rest == 0) return '$whole %';
  final frac = rest % 10 == 0
      ? '${rest ~/ 10}'
      : rest.toString().padLeft(2, '0');
  return '$whole,$frac %';
}

/// The movements of one accumulation register: date, kind of movement,
/// dimensions (with representations) and resources. A double click (or Enter)
/// on a row opens the card of its dimension objects.
class RegisterMovementsTable extends StatelessWidget {
  const RegisterMovementsTable({
    super.key,
    required this.movements,
    this.focusNode,
  });

  final RegisterMovements movements;
  final FocusNode? focusNode;

  @override
  Widget build(BuildContext context) {
    final reg = movements;
    if (reg.dims.isEmpty && reg.resources.isEmpty) {
      final cols = reg.columns;
      return DenseTable<Map<String, Object?>>(
        semanticsId: 'movements.${reg.register}',
        focusNode: focusNode,
        rows: reg.rows,
        columns: [
          for (final c in cols)
            GridColumn(
              id: c,
              role: _looksNumeric(reg, c) ? ColumnRole.amount : ColumnRole.text,
              label: _columnLabel(c),
              value: (row) => _cellText(c, row),
              flex: 2,
            ),
        ],
      );
    }
    final refDims = [
      for (final d in reg.dims)
        if (_isRef(d)) d,
    ];
    final dims = {for (final d in reg.dims) d.name: d};
    final resources = {for (final r in reg.resources) r.name: r};
    final amount = _cardAmountOf(reg.resources);
    // «Валюта → Сума у валюті → Сума, грн» by `currencyOf`, not
    // by the order the register declares its resources in
    final order = ColumnPolicy.order([
      for (final d in reg.dims)
        PolicyColumn(d.name, holdsCurrencyCode: !_isRef(d)),
      for (final r in reg.resources)
        PolicyColumn(
          r.name,
          currencyOf: r.currencyOf,
          isAmount: r.kind == FieldKind.amount.wire,
        ),
    ]);
    return DenseTable<Map<String, Object?>>(
      semanticsId: 'movements.${reg.register}',
      focusNode: focusNode,
      rows: reg.rows,
      onActivate: refDims.isEmpty
          ? null
          : (_, row) => _openDimension(context, refDims, row),
      columns: [
        GridColumn(
          id: 'date',
          role: ColumnRole.date,
          label: 'Дата',
          value: (row) => _cellText('date', row),
        ),
        GridColumn(
          id: 'sign',
          role: ColumnRole.code,
          label: 'Вид руху',
          value: (row) => _cellText('sign', row),
        ),
        for (final key in order)
          if (dims[key] case final d?)
            GridColumn(
              id: d.name,
              label: d.label,
              value: (row) =>
                  (row['${d.name}\$'] ?? row[d.name] ?? '').toString(),
              flex: 2,
            )
          else if (resources[key] case final res?)
            GridColumn(
              id: res.name,
              role: ColumnRole.amount,
              label: res.label,
              value: (row) => _resourceText(res, dims, row),
              card: res == amount ? RowCardPlace.amount : null,
            )
          else
            GridColumn(
              id: key,
              role: ColumnRole.code,
              label: 'Валюта',
              value: (row) => (row[key] ?? '').toString(),
            ),
      ],
    );
  }

  static bool _isRef(RegisterColumn d) =>
      d.refType != null && d.refType!.isNotEmpty;

  /// The resource that a collapsed movement card shows on the right: the first
  /// amount in hryvnias (`AMOUNT` without `currencyOf`), or else the first
  /// amount. It is not the last number of the row, such as «ПДВ», «Сума у
  /// валюті» or «Кількість». `null` if there is no amount: the card then
  /// follows the grid's rule.
  static RegisterColumn? _cardAmountOf(List<RegisterColumn> resources) {
    final amounts = [
      for (final r in resources)
        if (r.kind == FieldKind.amount.wire && !r.basisPoints) r,
    ];
    return amounts.where((r) => r.currencyOf == null).firstOrNull ??
        amounts.firstOrNull;
  }

  /// The text of a resource; a currency amount is blank in a hryvnia row
  /// ([ColumnPolicy]).
  static String _resourceText(
    RegisterColumn res,
    Map<String, RegisterColumn> dims,
    Map<String, Object?> row,
  ) {
    final cur = res.currencyOf;
    if (cur != null) {
      final dim = dims[cur];
      final code = ColumnPolicy.currencyIn(
        row,
        cur,
        holdsCurrencyCode: dim != null && !_isRef(dim),
      );
      if (!ColumnPolicy.showsCurrencyAmount(code)) return '';
    }
    // The kind of a resource is a string of the model yet
    // (`RegisterColumn.kind`).
    if (res.basisPoints) return basisPointsText(row[res.name]);
    if (res.kind == FieldKind.amount.wire) return Fmt.amount(row[res.name]);
    if (res.kind == FieldKind.qty.wire) return Fmt.qty(row[res.name]);
    return row[res.name]?.toString() ?? '';
  }

  Future<void> _openDimension(
    BuildContext context,
    List<RegisterColumn> dims,
    Map<String, Object?> row,
  ) async {
    // A dimension that can hold any catalog opens the catalog that its row
    // names (not «Сервер не містить довідника «catalog»»); a row that does not
    // name it offers nothing for that dimension.
    final targets = [
      for (final d in dims)
        if (row[d.name] case final Object id when id.toString().isNotEmpty)
          if (d.refType == FieldMeta.anyDocumentRef ||
              d.catalogTypeIn(row) != null)
            (d, id.toString(), (row['${d.name}\$'] ?? id).toString()),
    ];
    if (targets.isEmpty) return;
    var pick = 0;
    if (targets.length > 1) {
      final chosen = await showAppDialog<int>(
        context,
        builder: (context) => DrillMenuDialog<int>(
          key: const Key('reg-drill-menu'),
          title: 'Відкрити',
          options: [
            for (var i = 0; i < targets.length; i++)
              DrillMenuOption(
                key: Key('reg-drill-$i'),
                value: i,
                label: '${targets[i].$1.label}: ${targets[i].$3}',
              ),
          ],
        ),
      );
      if (chosen == null || !context.mounted) return;
      pick = chosen;
    }
    final (dim, id, _) = targets[pick];
    final location = dim.refType == FieldMeta.anyDocumentRef
        ? AppRoutes.document(id)
        : AppRoutes.catalogItem(dim.catalogTypeIn(row)!, id);
    unawaitedPush(context, location);
  }

  static String _columnLabel(String key) {
    final k = key.endsWith(r'$') ? key.substring(0, key.length - 1) : key;
    return switch (k) {
      'date' => 'Дата',
      'sign' => 'Вид руху',
      'qty' => 'Кількість',
      'amount' => 'Сума',
      'org' => 'Організація',
      'warehouse' => 'Склад',
      'item' => 'Номенклатура',
      'counterparty' => 'Контрагент',
      'contract' => 'Договір',
      'account' => 'Рахунок',
      'currency' => 'Валюта',
      'employee' => 'Працівник',
      'lineNo' => '№',
      _ => k,
    };
  }

  static String _cellText(String key, Map<String, Object?> row) {
    final v = row[key];
    if (v == null) return '';
    if (key == 'sign') {
      return v.toString() == '1' || v.toString() == '+1'
          ? 'Надходження'
          : (v.toString() == '-1' ? 'Вибуття' : v.toString());
    }
    if (key == 'date') return Fmt.date(v.toString());
    if (v is String && RegExp(r'^-?\d+\.\d+$').hasMatch(v)) {
      return Fmt.decimal(v);
    }
    return v.toString();
  }

  static bool _looksNumeric(RegisterMovements reg, String key) {
    if (key == 'sign' || key == 'date') return false;
    for (final r in reg.rows) {
      final v = r[key];
      if (v == null) continue;
      if (v is num) return true;
      return v is String && RegExp(r'^-?\d+(\.\d+)?$').hasMatch(v);
    }
    return false;
  }
}
