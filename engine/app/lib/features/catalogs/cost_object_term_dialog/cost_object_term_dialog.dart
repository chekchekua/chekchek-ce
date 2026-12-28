import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../../core/models/models.dart';
import '../../../core/ui/app_dialog/app_dialog.dart';
import '../../../core/ui/form_dialog/form_dialog.dart';
import '../cost_object_terms_api.dart';

/// Opens a new record of the cost object [object] of [org], or [record] to
/// change. Returns `true` if it was saved.
Future<bool> showCostObjectTermDialog(
  BuildContext context, {
  required String org,
  required String object,
  required String today,
  CostObjectTerm? record,
}) async =>
    await showAppDialog<CostObjectTerm>(
      context,
      builder: (_) => CostObjectTermDialog(
        org: org,
        object: object,
        today: today,
        record: record,
      ),
    ) !=
    null;

/// The names of the fields: those of the methods, so an error of the server
/// stands under its field.
const _term = 'term';
const _validFrom = 'validFrom';
const _price = 'price';
const _method = 'method';
const _hourPrice = 'hourPrice';
const _unbilledBefore = 'unbilledBefore';
const _expectedCosts = 'expectedCosts';

/// A record of a cost object from a date: the price of the contract, the way
/// its revenue is recognized, or the expected total costs. The kind of the
/// record says which fields the form has. A [FormDialog]: Enter moves to the
/// next field, Ctrl+Enter is «Записати».
class CostObjectTermDialog extends ConsumerWidget {
  const CostObjectTermDialog({
    super.key,
    required this.org,
    required this.object,
    required this.today,
    this.record,
  });

  final String org;
  final String object;

  /// The working date: a new record acts from the first day of its month.
  final String today;

  /// A saved record to change (its kind and date are kept).
  final CostObjectTerm? record;

  static Condition _of(CostObjectTermKind kind) =>
      Condition.fieldIn(_term, [kind.name]);

  List<FieldMeta> _fields(FieldMeta? method) {
    final hourly = Condition.all([
      _of(CostObjectTermKind.method),
      Condition.fieldIn(_method, [RevenueMethod.hourly.wire]),
    ]);
    return [
      FieldMeta(
        name: _term,
        label: 'Що задати',
        kind: FieldKind.enum_,
        required: true,
        readOnly: record != null,
        enumValues: [
          for (final k in CostObjectTermKind.values)
            EnumValue(value: k.name, label: k.label),
        ],
      ),
      FieldMeta(
        name: _validFrom,
        label: 'Діє з',
        kind: FieldKind.date,
        required: true,
        readOnly: record != null,
        hint:
            'Минулі місяці не перераховуються. Спосіб визнання доходу діє з '
            'першого дня місяця',
      ),
      FieldMeta(
        name: _price,
        label: CostObjectTermKind.price.label,
        kind: FieldKind.amount,
        visibleWhen: _of(CostObjectTermKind.price),
        hint:
            'Загальний дохід за договором, для етапу — ціна етапу. Порожньо — '
            'з цієї дати ціни немає',
      ),
      if (method != null)
        method.copyWith(
          name: _method,
          required: true,
          visibleWhen: _of(CostObjectTermKind.method),
        ),
      FieldMeta(
        name: _hourPrice,
        label: 'Ціна години без ПДВ',
        kind: FieldKind.amount,
        visibleWhen: hourly,
      ),
      FieldMeta(
        name: _unbilledBefore,
        label: 'Надано й не виставлено до цієї дати, без ПДВ',
        kind: FieldKind.amount,
        visibleWhen: hourly,
      ),
      FieldMeta(
        name: _expectedCosts,
        label: CostObjectTermKind.estimate.label,
        kind: FieldKind.amount,
        required: true,
        visibleWhen: _of(CostObjectTermKind.estimate),
        hint: 'Оцінка всіх витрат договору від початку до завершення',
      ),
    ];
  }

  static String? _text(Map<String, Object?> values, String name) =>
      switch (values[name]) {
        final String v when v.trim().isNotEmpty => v.trim(),
        _ => null,
      };

  static CostObjectTerm _valueOf(Map<String, Object?> v) {
    final kind = CostObjectTermKind.values.byName('${v[_term]}');
    final hourly =
        kind == CostObjectTermKind.method &&
        v[_method] == RevenueMethod.hourly.wire;
    return CostObjectTerm(
      kind: kind,
      validFrom: '${v[_validFrom]}',
      amount: _text(
        v,
        kind == CostObjectTermKind.price ? _price : _expectedCosts,
      ),
      method: _text(v, _method),
      hourPrice: hourly ? _text(v, _hourPrice) : null,
      unbilledBefore: hourly ? _text(v, _unbilledBefore) : null,
    );
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final r = record;
    final method = ref.watch(costObjectMethodFieldProvider).value;
    return FormDialog<CostObjectTerm>(
      id: 'cost-object-term',
      title: r == null ? "Умова об'єкта витрат: новий запис" : r.kind.label,
      fields: _fields(method),
      initial: {
        _term: (r?.kind ?? CostObjectTermKind.price).name,
        _validFrom: r?.validFrom ?? '${today.substring(0, 7)}-01',
        _price: r?.kind == CostObjectTermKind.price ? r?.amount : null,
        _method: r?.method ?? RevenueMethod.byActs.wire,
        _hourPrice: r?.hourPrice,
        _unbilledBefore: r?.unbilledBefore,
        _expectedCosts: r?.kind == CostObjectTermKind.estimate
            ? r?.amount
            : null,
      },
      org: org,
      save: (values) async {
        final term = _valueOf(values);
        await ref.read(costObjectTermsApiProvider).set(org, object, term);
        return term;
      },
    );
  }
}
