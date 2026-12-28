import 'package:oblik/module_sdk.dart';

import 'waybill_norm_panel.dart';

/// What the client module `fuel` of `fuel/` adds to the slots of the
/// generic screens (`fuel_module.dart`).
final fuelContributions = <Contribution>[
  // Shows a waybill's fuel norm beside its fields.
  documentForm.on(
    waybillDocType,
    DocumentExtension(
      wrap: (ctx, body) => WaybillWithNorm(doc: ctx.doc, fields: body),
    ),
  ),
];
