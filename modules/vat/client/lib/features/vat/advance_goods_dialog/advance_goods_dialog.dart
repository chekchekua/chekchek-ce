import 'package:material_ui/material_ui.dart';
import 'package:oblik/module_sdk.dart';

import '../vat_models.dart';

/// The field of a row of a payment, by their positions in the list.
String _fieldName(int advance, int row) => 'row-$advance-$row';

/// «Товари часткових передоплат» before «Сформувати ПН за період»: a payment
/// for a part of an invoice for payment pays for all its rows in proportion,
/// unless the accountant enters the amounts of the rows it pays for.
///
/// One group of fields per payment, one amount per row of its invoice. A
/// payment left blank goes in proportion. The server checks that the amounts
/// make the payment; its messages show under the fields. Returns the result of
/// [generate], or `null` if cancelled (nothing is generated then).
Future<GenerateResult?> showAdvanceGoodsDialog(
  BuildContext context, {
  required List<AdvanceGoods> advances,
  required Future<GenerateResult> Function(List<AdvanceRowPick> picks) generate,
}) => showAppDialog<GenerateResult>(
  context,
  builder: (_) => AdvanceGoodsDialog(advances: advances, generate: generate),
);

/// The dialog of [showAdvanceGoodsDialog].
class AdvanceGoodsDialog extends StatelessWidget {
  const AdvanceGoodsDialog({
    super.key,
    required this.advances,
    required this.generate,
  });

  final List<AdvanceGoods> advances;
  final Future<GenerateResult> Function(List<AdvanceRowPick> picks) generate;

  /// «Оплата № 7 від 05.11.2026, ТОВ «Покупець» — 4 800,00 грн».
  static String _title(AdvanceGoods a) => [
    'Оплата${a.number == null ? '' : ' № ${a.number}'} від ${Fmt.date(a.date)}',
    if (a.counterpartyName?.isNotEmpty ?? false) ', ${a.counterpartyName}',
    ' — ${Fmt.amount(a.amount)} грн',
  ].join();

  List<FieldMeta> get _fields => [
    for (final (i, a) in advances.indexed)
      for (final (j, r) in a.rows.indexed)
        FieldMeta(
          name: _fieldName(i, j),
          label: '${r.line}. ${r.description}',
          kind: FieldKind.amount,
          facet: _title(a),
          hint:
              'Не оплачено ${Fmt.amount(r.open)}; '
              'пропорційно ${Fmt.amount(r.part)}',
        ),
  ];

  /// The rows with an amount, in the order of the request, with the field of
  /// each.
  List<({String field, AdvanceRowPick pick})> _picks(
    Map<String, Object?> values,
  ) => [
    for (final (i, a) in advances.indexed)
      for (final (j, r) in a.rows.indexed)
        if (values[_fieldName(i, j)]?.toString() case final amount?
            when amount.isNotEmpty)
          (
            field: _fieldName(i, j),
            pick: AdvanceRowPick(
              source: a.source,
              line: r.line,
              amount: amount,
            ),
          ),
  ];

  Future<GenerateResult> _save(Map<String, Object?> values) async {
    final picks = _picks(values);
    try {
      return await generate([for (final p in picks) p.pick]);
    } on RpcException catch (e) {
      throw _atFields(e, [for (final p in picks) p.field]);
    }
  }

  static final _path = RegExp(r'^advanceRows\[(\d+)\]');

  /// The messages for `advanceRows[n].…` at the fields the rows came from.
  static Object _atFields(RpcException e, List<String> fields) {
    final errors = ValidationErrors.of(e);
    if (errors.isEmpty) return e;
    String? fieldOf(ValidationError m) {
      final n = int.tryParse(_path.firstMatch(m.key)?.group(1) ?? '');
      return n != null && n < fields.length ? fields[n] : m.fieldPath;
    }

    return RpcException(
      code: e.code,
      message: e.message,
      data: {
        'messages': [
          for (final m in errors.all)
            {'field': ?fieldOf(m), 'message': m.message},
        ],
      },
    );
  }

  @override
  Widget build(BuildContext context) => FormDialog<GenerateResult>(
    id: 'advance-goods',
    title: 'Товари часткових передоплат',
    message:
        'Оплата менша за рахунок. Вкажіть, за які позиції вона і на яку суму '
        'з ПДВ, або залиште поля порожніми — тоді податкова накладна візьме '
        'всі позиції рахунка пропорційно.',
    fields: _fields,
    size: DialogSize.large,
    saveLabel: 'Сформувати ПН',
    save: _save,
  );
}
