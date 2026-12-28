// The client packages of the workspace as one tree, for the architecture
// guards (test/architecture/). The client is a shell (this package) and a
// package per module (modules/<m>/client) and the composition
// (edition/client), members of one pub workspace (pubspec.yaml). A
// module package keeps the folders the module had in the one client —
// `lib/features/<x>/`, `test/features/<x>/` — so a guard reads every
// package by the paths of the one client and holds for each of them: the
// zones of the modules (module_zones.dart), the mirror of a component and
// its harness (a4_rules.dart), the style of every screen.
import 'dart:io';

/// The folders of the client packages of the workspace, from the folder
/// the tests run in: the members of `pubspec.yaml` (`workspace:`) in its
/// order, the shell first. Without a workspace — this package alone. A
/// module over the books (`tier = "extension"` in the `module.toml` next
/// to its client) is written against the SDK of the modules, not the screens
/// of the shell: its own package gate checks it, not these guards. [shell] is
/// the folder of this package from the folder the tests run in (a guard of
/// another package reads the client too).
List<String> workspacePackages({String shell = '.'}) {
  final root = shell == '.' ? '../..' : '$shell/../..';
  final pubspec = File('$root/pubspec.yaml');
  if (!pubspec.existsSync()) return [shell];
  final here = Directory(shell).resolveSymbolicLinksSync();
  final out = <String>[];
  var inList = false;
  for (final line in pubspec.readAsLinesSync()) {
    if (RegExp(r'^workspace:\s*$').hasMatch(line)) {
      inList = true;
      continue;
    }
    if (!inList) continue;
    final m = RegExp(r'^\s+-\s+(\S+)\s*$').firstMatch(line);
    if (m != null) {
      final dir = Directory('$root/${m[1]}');
      if (!dir.existsSync()) continue;
      final manifest = File('${dir.parent.path}/module.toml');
      if (manifest.existsSync() &&
          RegExp(
            r'^tier\s*=\s*"extension"',
            multiLine: true,
          ).hasMatch(manifest.readAsStringSync())) {
        continue;
      }
      out.add(dir.resolveSymbolicLinksSync() == here ? shell : '$root/${m[1]}');
    } else if (line.trim().isNotEmpty && !line.trimLeft().startsWith('#')) {
      inList = false;
    }
  }
  if (!out.contains(shell)) out.insert(0, shell);
  return out;
}

/// Path inside the tree → the file, for every file under the top folders
/// asked so far.
final Map<String, String> _files = {};
final Set<String> _tops = {};

void _index(String top) {
  if (!_tops.add(top)) return;
  for (final package in workspacePackages()) {
    final dir = Directory(package == '.' ? top : '$package/$top');
    if (!dir.existsSync()) continue;
    final found = [
      for (final f in dir.listSync(recursive: true).whereType<File>())
        f.path.replaceAll(r'\', '/'),
    ]..sort();
    for (final real in found) {
      final inside = package == '.' ? real : real.substring(package.length + 1);
      // a path two packages have (`test/flutter_test_config.dart`): the
      // second keeps its folder
      _files[_files.containsKey(inside) ? real : inside] = real;
    }
  }
}

/// Every Dart file under [top] (`lib`, `test`, a folder in them) of every
/// client package, as (path inside its package, source); a path another
/// package already has comes with the folder of its package
/// (`../../modules/vat/client/test/flutter_test_config.dart`).
Iterable<(String, String)> workspaceDartSources(String top) sync* {
  final first = top.split('/').first;
  _index(first);
  for (final MapEntry(key: path, value: real) in _files.entries) {
    if (!path.endsWith('.dart')) continue;
    if (path != top && !path.startsWith('$top/')) continue;
    yield (path, File(real).readAsStringSync());
  }
}
