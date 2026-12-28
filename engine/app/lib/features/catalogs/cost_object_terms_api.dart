import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/json.dart';
import '../../core/models/models.dart';
import '../../core/providers.dart';
import '../../core/reload_on_changes.dart';
import '../../core/rpc/rpc_client.dart';

/// The dated records of a cost object that the closing takes its revenue and
/// its cost of sales from: they are not fields of the card, because a
/// supplementary agreement changes them from its date (`analytics.price.*`,
/// `analytics.revenueMethod.*`, `analytics.estimate.set`).
const costObjectPriceSetMethod = 'analytics.price.set';
const costObjectMethodSetMethod = 'analytics.revenueMethod.set';
const costObjectEstimateSetMethod = 'analytics.estimate.set';

/// The information register of the revenue recognition methods: the labels of
/// the methods come from the model.
const _methodsRegister = 'cost_object_revenue_methods';

/// What a record of a cost object sets.
enum CostObjectTermKind {
  price('Ціна договору без ПДВ', costObjectPriceSetMethod),
  method('Спосіб визнання доходу', costObjectMethodSetMethod),
  estimate('Очікувані загальні витрати', costObjectEstimateSetMethod);

  const CostObjectTermKind(this.label, this.setMethod);

  final String label;

  /// The method that writes a record of the kind.
  final String setMethod;
}

/// A record of a cost object from a date.
class CostObjectTerm {
  const CostObjectTerm({
    required this.kind,
    required this.validFrom,
    this.amount,
    this.method,
    this.hourPrice,
    this.unbilledBefore,
  });

  final CostObjectTermKind kind;

  /// The date the record acts from (ISO).
  final String validFrom;

  /// The price or the expected costs; `null` for a price that ends on the date.
  final String? amount;

  /// The code of the revenue recognition method ([CostObjectTermKind.method]).
  final String? method;
  final String? hourPrice;
  final String? unbilledBefore;

  /// The parameters of [CostObjectTermKind.setMethod].
  JsonMap toInput() => switch (kind) {
    CostObjectTermKind.price => {'validFrom': validFrom, 'price': ?amount},
    CostObjectTermKind.method => {
      'validFrom': validFrom,
      'method': method,
      'hourPrice': ?hourPrice,
      'unbilledBefore': ?unbilledBefore,
    },
    CostObjectTermKind.estimate => {
      'validFrom': validFrom,
      'expectedCosts': amount,
    },
  };
}

/// Typed calls for the records of a cost object.
class CostObjectTermsApi {
  const CostObjectTermsApi(this.rpc);

  final Rpc rpc;

  /// The records of [object] in [org], by date.
  Future<List<CostObjectTerm>> list(String org, String object) async {
    final params = {'org': org, 'costObject': object};
    Future<JsonReader> read(String method) async =>
        JsonReader(asJsonMap(await rpc.call(method, params), method));

    final prices = await read('analytics.price.list');
    final methods = await read('analytics.revenueMethod.list');
    return [
      for (final m in prices.mapList('records'))
        CostObjectTerm(
          kind: CostObjectTermKind.price,
          validFrom: JsonReader(m).requireString('validFrom'),
          amount: JsonReader(m).optString('price'),
        ),
      for (final m in methods.mapList('methods'))
        CostObjectTerm(
          kind: CostObjectTermKind.method,
          validFrom: JsonReader(m).requireString('validFrom'),
          method: JsonReader(m).optString('method'),
          hourPrice: JsonReader(m).optString('hourPrice'),
          unbilledBefore: JsonReader(m).optString('unbilledBefore'),
        ),
      for (final m in methods.mapList('estimates'))
        CostObjectTerm(
          kind: CostObjectTermKind.estimate,
          validFrom: JsonReader(m).requireString('validFrom'),
          amount: JsonReader(m).optString('expectedCosts'),
        ),
    ]..sort((a, b) => a.validFrom.compareTo(b.validFrom));
  }

  /// Writes [term]; a record of the same kind and date is replaced.
  Future<void> set(String org, String object, CostObjectTerm term) => rpc.call(
    term.kind.setMethod,
    {'org': org, 'costObject': object, ...term.toInput()},
  );
}

final costObjectTermsApiProvider = Provider<CostObjectTermsApi>(
  (ref) => CostObjectTermsApi(ref.watch(rpcProvider)),
);

/// The records of a cost object in an organization.
final costObjectTermsProvider = FutureProvider.autoDispose
    .family<List<CostObjectTerm>, ({String org, String object})>((ref, key) {
      reloadOnChanges(ref, (c) => c.isCatalog);
      return ref.watch(costObjectTermsApiProvider).list(key.org, key.object);
    });

/// The field «Спосіб визнання доходу» of the model, with the methods and their
/// labels; `null` until the model is read.
final costObjectMethodFieldProvider = FutureProvider.autoDispose<FieldMeta?>(
  (ref) async => infoRegisterValues(
    await metaModelOf(ref),
    _methodsRegister,
  ).where((f) => f.kind == FieldKind.enum_).firstOrNull,
);
