import 'package:oblik/module_sdk.dart';

import 'finance_contributions.dart';

/// The client part of the backend module `finance` in `finance/`; listed
/// only by `edition/client/lib/modules.dart`.
final financeModule = ClientModule(
  'finance',
  label: 'Кредити, депозити й оренда',
  contributes: financeContributions,
);
