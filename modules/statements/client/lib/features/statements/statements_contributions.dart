import 'package:oblik/module_sdk.dart';

import 'statements_models.dart';
import 'statements_routes.dart';

/// The remark of a package whose column «На початок звітного року» is the opening
/// balances (`StatementsNotice::PackageYearStartFromOpening` of the server).
const _yearStartFromOpening = 'statements.package_year_start_from_opening';

/// What the client module `statements` of `statements/` adds to the slots of the
/// generic screens (`statements_module.dart`).
final statementsContributions = <Contribution>[
  // The financial statements of a month in the menu «Звіти» of «Закриття
  // періоду», after «Оборотно-сальдова відомість».
  closingPage.add(
    const ClosingExtension(
      reports: [
        ClosingReport('statements.balance_sheet', 'Баланс', order: 30),
        ClosingReport(
          'statements.income_statement',
          'Звіт про фінансові результати',
          order: 40,
        ),
      ],
    ),
  ),
  regformRemedy.on(_yearStartFromOpening, _enterComparatives),
  regformRemedy.on(previousYearMissing, _enterComparatives),
];

/// Opens the comparatives of the period of the package.
final _enterComparatives = RegformRemedy(
  label: 'Ввести порівняльні показники',
  location: (ctx) => Uri(
    path: StatementsRoutes.root,
    queryParameters: {
      'tab': 'comparatives',
      'to': Period(ctx.period.year, ctx.period.month).toIso,
    },
  ).toString(),
);
