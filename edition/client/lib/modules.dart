// The edition of the open program: the only file that names every client module
// and the modules of its server. It is the data of the edition, and `main.dart`
// is its entry point. The shell knows no modules. The rule for switching
// modules off (`--dart-define=OBLIK_MODULES_OFF=<codes>`, the same define and
// the same codes as the server) is in `engine/app/lib/core/modules/compose.dart`. The shell,
// the core and the generic features read the modules through
// `activeModulesProvider` (`engine/app/lib/core/modules/active_modules.dart`), which
// `main.dart` fills with [clientModules] through `runOblik` (`bootstrap.dart`).
// engine/app/test/architecture/module_boundaries_test.dart enforces these boundaries.
import 'package:oblik/core/modules/client_module.dart';
import 'package:oblik/core/modules/compose.dart';
import 'package:oblik_assets/features/assets/assets_module.dart';
import 'package:oblik_cash/features/bank/bank_module.dart';
import 'package:oblik_payroll/features/diia_city/diia_city_module.dart';
import 'package:oblik_finance/features/finance/finance_module.dart';
import 'package:oblik_fop/features/fop/fop_module.dart';
import 'package:oblik_fuel/features/fuel/fuel_module.dart';
import 'package:oblik_payroll/features/hr/hr_module.dart';
import 'package:oblik_inventory/features/inventory/inventory_module.dart';
import 'package:oblik_localtax/features/localtax/localtax_module.dart';
import 'package:oblik_migration/features/migration/migration_module.dart';
import 'package:oblik_payroll/features/payroll/payroll_module.dart';
import 'package:oblik_production/features/production/production_module.dart';
import 'package:oblik_closing/features/profit_tax/profit_tax_module.dart';
import 'package:oblik/features/regforms/regforms_module.dart';
import 'package:oblik_retail/features/retail/retail_module.dart';
import 'package:oblik_statements/features/statements/statements_module.dart';
import 'package:oblik_trade/features/trade/trade_module.dart';
import 'package:oblik_vat/features/vat/vat_module.dart';

/// Every client module of the open program, in the order of the server modules
/// (`edition_community::EDITION`, the «Модулі» table in docs/api). The
/// additions to a slot come in this order, so module buttons and panels keep
/// the same order on every screen. `regforms` belongs to the platform: it has
/// no pages here, only additions. The modules of the Enterprise edition (the
/// report builder) are not here: its client adds them to these in its own entry
/// point.
final openClientModules = <ClientModule>[
  regformsModule,
  tradeModule,
  inventoryModule,
  productionModule,
  retailModule,
  bankModule,
  vatModule,
  assetsModule,
  payrollModule,
  hrModule,
  diiaCityModule,
  fopModule,
  financeModule,
  localTaxModule,
  fuelModule,
  statementsModule,
  profitTaxModule,
  migrationModule,
];

/// The client modules of this build: [openClientModules] without the modules
/// that `--dart-define=OBLIK_MODULES_OFF=<codes>` switches off
/// ([composeClientModules]). A build without the define has every module.
final clientModules = composeClientModules(
  openClientModules,
  requires: serverModuleRequires,
  off: modulesOffDefine,
);

/// The codes of the modules that a build switches off, separated by commas: the
/// same define and the same codes as the server (`OBLIK_MODULES_OFF` of the
/// edition binary, `edition/src/main.rs`).
const modulesOffDefine = String.fromEnvironment('OBLIK_MODULES_OFF');

/// The modules of this edition's `ledgerd` server (the engine platform and
/// `edition_community::EDITION`, the «Модулі» table in docs/api), each with the
/// modules it requires (`server::modules::requires`: the contributors to its
/// required points, transitively). Switching a module off also switches off
/// every module that requires it, as the server does
/// (`server::Composition::without`), so the client never keeps a module whose
/// server part is missing from the build. test/modules_test.dart checks the
/// codes and requirements against docs/api (the «Потребує» column of its
/// «Модулі» table).
const serverModuleRequires = <String, Set<String>>{
  'engine': {},
  'print': {},
  'regforms': {},
  'trade': {},
  'inventory': {},
  'production': {'inventory'},
  'retail': {'inventory'},
  'cash': {},
  'vat': {},
  'assets': {},
  'payroll': {},
  'fop': {},
  'finance': {'assets'},
  'localtax': {},
  'fuel': {'inventory'},
  'consignment': {'inventory'},
  'excise': {},
  'statements': {},
  'closing': {'statements'},
  'demo': {},
  'migration': {},
};
