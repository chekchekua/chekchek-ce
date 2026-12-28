// Writes the typed client of every module that has a `server_api.yaml` in the
// folder of its client (tool/server_api/generate.dart says what and why).
//
// Usage, from engine/app/:
//   dart run tool/server_api.dart              rewrite the generated files
//   dart run tool/server_api.dart --check      exit 1 when one is out of date
//   dart run tool/server_api.dart --in <openrpc.json>
//   dart run tool/server_api.dart <folder of a client>…   only these modules
// The document is ../docs/api/openrpc.json (`ledgerd api-docs`) unless --in
// names another one. The places the server does not describe are listed: their
// fix is the type of the answer on the server.
import 'dart:convert';
import 'dart:io';

import '../test/architecture/workspace_sources.dart';
import 'server_api/generate.dart';
import 'server_enums/generate.dart' show discoverPath;

void main(List<String> args) {
  final rest = [...args];
  final check = rest.remove('--check');
  var input = discoverPath;
  if (rest.indexOf('--in') case final at when at >= 0) {
    input = rest[at + 1];
    rest.removeRange(at, at + 2);
  }
  final doc =
      jsonDecode(File(input).readAsStringSync()) as Map<String, Object?>;
  for (final package in rest.isEmpty ? workspacePackages() : rest) {
    final declared = File('$package/$declarationName');
    if (!declared.existsSync()) continue;
    final declaration = parseDeclaration(declared.readAsStringSync());
    final (:text, :untyped) = generateServerApi(doc, declaration);
    final out = File('$package/${declaration.out}');
    final current = out.existsSync() && out.readAsStringSync() == text;
    if (!current && check) {
      stderr.writeln(
        'server_api: ${out.path} is not the methods of $input — run: '
        'cd engine/app && dart run tool/server_api.dart',
      );
      exitCode = 1;
      continue;
    }
    if (!current) out.writeAsStringSync(text);
    stdout.writeln(
      'server_api: ${out.path} — ${current ? 'current' : 'written'}',
    );
    for (final place in untyped) {
      stdout.writeln('  not described: $place');
    }
  }
}
