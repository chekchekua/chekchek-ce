import 'package:material_ui/material_ui.dart';
import 'package:oblik/module_sdk.dart';

import 'employee_terms_note/employee_terms_note.dart';
import 'hr_api.dart' show HrCodes;

/// What the client module `payroll` of `hr/` adds to the slots of the
/// generic screens (`hr_module.dart`).
final hrContributions = <Contribution>[
  // Adds a tab with the employee's documents beside the card's «Проводки»: the
  // payroll, orders, advance reports and payments where the employee is a
  // party. The line above the fields names the terms of the last transfer.
  catalogCard.on(
    HrCodes.employee,
    CatalogExtension(
      wrap: (ctx, fields) => EmployeeTermsNote(ctx: ctx, fields: fields),
      tabs: (ctx) => [
        CatalogSideTab(
          'Документи',
          key: const Key('employee-tab-documents'),
          PartyDocumentsPanel(
            key: ValueKey('documents:${ctx.item.id}'),
            party: ctx.item.id!,
            // An employee belongs to their own organization (`orgScoped`).
            org: ctx.org,
          ),
        ),
      ],
    ),
  ),
];
