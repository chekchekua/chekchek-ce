// Architecture guard for the contract of the client modules
// (`lib/module_sdk.dart`).
//
// * SDKIMPORT: a file of a module folder imports from the program something
//   other than the contract (its own module is free to it);
// * SDKFEATURE: the contract exports a file of a feature that is neither a slot
//   nor a value a slot passes ([slotValueFiles]). A widget that modules share
//   lives in `core/ui/`;
// * SDKNAMES: the contract exports a file of a feature whole, without `show`:
//   the internals of a screen would become a promise;
// * SDKREASON: an export stands in a block without a `///` that says what it is
//   for.
//
// The guard is strict: there is no list of exceptions.
//
// After merging a branch written against the files of the program:
// `dart run tool/module_sdk_imports.dart --write`.
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import 'module_zones.dart';
import 'source_scanner.dart';

/// The contract, relative to `lib/`.
const contract = 'module_sdk.dart';

/// The files of features that the contract exports besides the slots
/// (`*_slots.dart`, `*_extensions.dart`): what the slots pass to a module.
const slotValueFiles = <String>{
  // The open document of a document form, which an addition reads and changes.
  'features/documents/document_editor.dart',
  // Where the files of the regulated reporting go.
  'features/regforms/regforms_output.dart',
  // The draft of the wizard and the fields that a part of a step draws.
  'features/setup/setup_fields.dart',
  'features/setup/setup_logic.dart',
};

/// The files of the program that [source] of the module file [path] (relative
/// to `lib/`) imports past the contract.
List<({String target, int line})> pastContract(String path, String source) {
  final module = zoneOf(path)?.module;
  if (module == null) return const [];
  return [
    for (final i in importsOf(path, source))
      if (i.target != contract && zoneOf(i.target)?.module != module) i,
  ];
}

/// One `export` of the contract: the file, its `show` / `hide`, and whether its
/// block has a reason.
typedef ContractExport = ({
  String target,
  String combinator,
  bool reasoned,
  int line,
});

/// The exports of the contract. A block is the lines between two empty ones.
List<ContractExport> contractExports(String source) {
  final out = <ContractExport>[];
  var offset = 0;
  for (final block in source.split('\n\n')) {
    final reasoned = RegExp('^/// ', multiLine: true).hasMatch(block);
    for (final m in RegExp(
      r"^export '([^']+)'([^;]*);",
      multiLine: true,
    ).allMatches(block)) {
      out.add((
        target: m[1]!,
        combinator: m[2]!.trim(),
        reasoned: reasoned,
        line: lineOf(source, offset + m.start),
      ));
    }
    offset += block.length + 2;
  }
  return out;
}

/// What is wrong with the exports of the contract.
List<String> contractFaults(String source) => [
  for (final e in contractExports(source)) ...[
    if (e.target.startsWith('features/')) ...[
      if (!e.target.endsWith('_slots.dart') &&
          !e.target.endsWith('_extensions.dart') &&
          !slotValueFiles.contains(e.target))
        'SDKFEATURE lib/$contract:${e.line}: ${e.target}: move the shared '
            'widget to core/ui/, or make it a slot',
      if (!e.combinator.startsWith('show'))
        'SDKNAMES lib/$contract:${e.line}: ${e.target}: name what a module '
            'needs (show)',
    ],
    if (!e.reasoned)
      'SDKREASON lib/$contract:${e.line}: ${e.target}: say in a /// above the '
          'block why a module needs it',
  ],
];

void main() {
  group('the scanner', () {
    test('a module imports the contract and its own files', () {
      List<String> past(String path, String code) => [
        for (final i in pastContract(path, code)) '${i.target}:${i.line}',
      ];
      expect(
        past('features/hr/hr_page.dart', """
import 'package:flutter/widgets.dart';
import 'package:oblik/module_sdk.dart';
import '../payroll/payroll_api.dart';
import 'hr_api.dart';
"""),
        isEmpty,
      );
      expect(
        past('features/vat/vat_page/v.dart', """
import '../../../core/json.dart';
import '../../regforms/regforms_api.dart';
import 'package:oblik/features/catalogs/catalog_slots.dart';
"""),
        [
          'core/json.dart:1',
          'features/regforms/regforms_api.dart:2',
          'features/catalogs/catalog_slots.dart:3',
        ],
      );
      expect(
        past('features/regforms/r.dart', "import '../../core/json.dart';"),
        ['core/json.dart:1'],
      );
      // Not a module.
      expect(
        past('features/reports/r.dart', "import '../../app.dart';"),
        isEmpty,
      );
    });

    test('the exports of the contract', () {
      expect(
        [
          for (final f in contractFaults("""
/// The tables.
export 'core/ui/table.dart';
export 'features/a/a_slots.dart' show a;

export 'core/json.dart';

/// The screen of a feature.
export 'features/a/a_page.dart' show APage;
export 'features/b/b_extensions.dart';
"""))
            f.split(': ').take(2).join(' '),
        ],
        [
          'SDKREASON lib/module_sdk.dart:5 core/json.dart',
          'SDKFEATURE lib/module_sdk.dart:8 features/a/a_page.dart',
          'SDKNAMES lib/module_sdk.dart:9 features/b/b_extensions.dart',
        ],
      );
    });
  });

  test('the modules import the contract only', () {
    final faults = <String>[];
    for (final (file, source) in libSources()) {
      final path = file.substring('lib/'.length);
      for (final i in pastContract(path, source)) {
        faults.add('SDKIMPORT $file:${i.line}: ${i.target}');
      }
    }
    expect(
      faults,
      isEmpty,
      reason:
          'A module takes from the program only package:oblik/$contract: '
          'dart run tool/module_sdk_imports.dart --write',
    );
  });

  test('the contract exports slots, their values and the core', () {
    final source = File('lib/$contract').readAsStringSync();
    expect(contractExports(source), isNotEmpty);
    expect(contractFaults(source), isEmpty);
    final targets = {for (final e in contractExports(source)) e.target};
    expect(slotValueFiles.difference(targets), isEmpty);
  });
}
