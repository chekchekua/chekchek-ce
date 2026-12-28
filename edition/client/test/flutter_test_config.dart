// The tests of this package run under the configuration of the shell
// (engine/app/test/flutter_test_config.dart), with its test support reading its
// files from the folder of the shell, and start with the client modules of
// the composition: every module of Community.
import 'dart:async';

import 'package:oblik_community/modules.dart';

import '../../../engine/app/test/flutter_test_config.dart' as shell;
import '../../../engine/app/test/support/support_dir.dart';
import '../../../engine/app/test/support/test_modules.dart';

Future<void> testExecutable(FutureOr<void> Function() testMain) {
  supportDir = '../../engine/app/test/support';
  testClientModules = clientModules;
  return shell.testExecutable(testMain);
}
