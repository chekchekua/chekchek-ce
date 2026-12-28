// The client modules a test starts with when it names none (`pumpApp`,
// `pumpDialog`, the panel of a test module): those of the package the test
// runs in. The shell has its own here; the package of a module sets its
// own and the ones it requires, the composition (edition/client) every
// module, each in its `test/flutter_test_config.dart`. A test of the shell
// that needs a module lives in the composition.
import 'package:oblik/core/modules/client_module.dart';
import 'package:oblik/features/regforms/regforms_module.dart';

/// The modules of [pumpApp] and of the dialogs of a test when it names none.
List<ClientModule> testClientModules = [regformsModule];
