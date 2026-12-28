// The tests of this package run under the configuration of the shell
// (engine/app/test/flutter_test_config.dart), with its test support reading its
// files from the folder of the shell, and start with the client modules of
// this package and the ones it requires (`testClientModules`).
import 'dart:async';

import 'package:oblik/features/regforms/regforms_module.dart';
import 'package:oblik_payroll/features/diia_city/diia_city_module.dart';
import 'package:oblik_payroll/features/hr/hr_module.dart';
import 'package:oblik_payroll/features/payroll/payroll_module.dart';

import '../../../../engine/app/test/flutter_test_config.dart' as shell;
import '../../../../engine/app/test/support/support_dir.dart';
import '../../../../engine/app/test/support/test_modules.dart';

Future<void> testExecutable(FutureOr<void> Function() testMain) {
  supportDir = '../../../engine/app/test/support';
  testClientModules = [regformsModule, payrollModule, hrModule, diiaCityModule];
  return shell.testExecutable(testMain);
}
