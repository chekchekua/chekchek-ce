import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart' hide LoadingIndicator;

import '../../../../core/format/period.dart';
import '../../../../core/providers.dart';
import '../../../../core/routes.dart';
import 'panel_doc.dart';

String joinNames(List<String> names, String sep) =>
    names.where((n) => n.isNotEmpty).join(sep);

/// First and last day (`YYYY-MM-DD`) of the month of [date].
(String, String) monthOf(String date) {
  final p = Period.tryParse(date.length >= 7 ? date.substring(0, 7) : date);
  if (p == null) return (date, date);
  return (p.fromIso, p.toIso);
}

/// The detail of «ОСВ по рахунку» from a posting: «Деталізація 1» is the first
/// subconto kind of [account]; while the chart is not loaded, it is the first
/// subconto of the account by the old `bySubconto`.
Map<String, Object> firstDetail(BuildContext context, String account) {
  final accounts = ProviderScope.containerOf(
    context,
    listen: false,
  ).read(accountsProvider).value;
  final kinds = accounts?[account]?.subconto ?? const <String>[];
  return kinds.isEmpty ? {'bySubconto': 1} : {'detail1': kinds.first};
}

/// Opens «Картка рахунку [account]» for the month of [doc] with the subconto of
/// the entry ([subIds], blank positions skipped). [subNames] (`drSub$`, the
/// same positions) go along as `subN$`, so the report shows names, not ids.
void openAccountCard(
  BuildContext context,
  PanelDoc doc,
  String account,
  List<String?> subIds, [
  List<String> subNames = const [],
]) {
  if (account.isEmpty) return;
  final (from, to) = monthOf(doc.date);
  unawaitedPush(
    context,
    AppRoutes.report(
      'account_card',
      params: {
        'org': doc.org,
        'from': from,
        'to': to,
        'account': account,
        for (var i = 0; i < subIds.length && i < 3; i++)
          if (subIds[i] != null) ...{
            'sub${i + 1}': subIds[i],
            if (i < subNames.length && subNames[i].isNotEmpty)
              'sub${i + 1}\$': subNames[i],
          },
      },
      run: true,
    ),
  );
}

/// `context.push` whose result nobody waits for.
void unawaitedPush(BuildContext context, String location) {
  context.push<Object?>(location).ignore();
}
