// Points the imports of the client modules at the contract
// (`lib/module_sdk.dart`). Run it from engine/app/ after merging a branch that
// was written against the files of the program:
//
//     dart run tool/module_sdk_imports.dart           # what it would change
//     dart run tool/module_sdk_imports.dart --write   # changes the files
//     dart format lib test && dart analyze
//
// 1. In every file of the client (and of the folders given as arguments, such
//    as a package that imports `package:oblik/…`) an import of a file that has
//    moved ([movedFiles]) gets its new address.
// 2. In a folder of a module every import of a file of the program outside the
//    module is dropped, and one `import 'package:oblik/module_sdk.dart';` takes
//    their place. An import that is there already stays as it is, with its
//    `hide`.
//
// Running it again changes nothing. What the contract lacks is an error of the
// analyzer: the module takes another way (a slot, a part that is in the
// contract), or the name joins `lib/module_sdk.dart` with its reason. An import
// with a prefix, or an export of a file of the program, is left alone and
// reported.
import 'dart:io';

import '../test/architecture/module_zones.dart';
import '../test/architecture/source_scanner.dart' show normalizePath;

/// The contract, as a module imports it.
const contractImport = 'package:oblik/module_sdk.dart';

/// The files that went from the features and the shell to the core, relative to
/// `lib/`: old address → new address.
const movedFiles = <String, String>{
  'shell/routes.dart': 'core/routes.dart',
  'features/catalogs/catalog_item_page/object_entries_panel.dart':
      'core/ui/catalog_panels/object_entries_panel.dart',
  'features/catalogs/catalog_item_page/party_documents_panel.dart':
      'core/ui/catalog_panels/party_documents_panel.dart',
  'features/closing/diagnostic_view.dart':
      'core/ui/diagnostic_view/diagnostic_view.dart',
  'features/dashboard/dashboard_page/all_good.dart':
      'core/ui/all_good/all_good.dart',
  'features/documents/document_status.dart': 'core/ui/document_status.dart',
  'features/documents/made_documents.dart': 'core/ui/made_documents.dart',
  'features/print/pdf_opener.dart': 'core/print/pdf_opener.dart',
  'features/print/pdf_platform.dart': 'core/print/pdf_platform.dart',
  'features/print/pdf_platform_io.dart': 'core/print/pdf_platform_io.dart',
  'features/print/pdf_platform_web.dart': 'core/print/pdf_platform_web.dart',
  'features/print/print_actions.dart': 'core/print/print_actions.dart',
  'features/print/print_button.dart': 'core/print/print_button.dart',
  'features/print/print_intent.dart': 'core/print/print_intent.dart',
  'features/print/print_target.dart': 'core/print/print_target.dart',
  'features/regforms/regforms_print.dart': 'core/print/print_service.dart',
  'features/reports/embedded_report.dart':
      'core/ui/report/embedded_report.dart',
  'features/reports/period_report_view.dart':
      'core/ui/report/period_report_view.dart',
  'features/reports/print_failure.dart': 'core/print/print_failure.dart',
  'features/reports/print_service_browser.dart':
      'core/print/print_service_browser.dart',
  'features/reports/print_service_io.dart': 'core/print/print_service_io.dart',
  'features/reports/print_service_web.dart':
      'core/print/print_service_web.dart',
  'features/reports/print_service.dart': 'core/print/print_service.dart',
  'features/reports/report_logic.dart': 'core/ui/report/report_logic.dart',
  'features/reports/report_table.dart':
      'core/ui/report/report_table/report_table.dart',
  'features/reports/report_table/report_table.dart':
      'core/ui/report/report_table/report_table.dart',
  'features/documents/table_section_grid.dart':
      'features/documents/table_section_grid/table_section_grid.dart',
  'features/sections/recent_documents.dart':
      'core/ui/recent_documents/recent_documents.dart',
};

void main(List<String> args) {
  final write = args.contains('--write');
  final roots = [
    for (final d in ['lib', 'test', 'integration_api', 'integration_test'])
      if (Directory(d).existsSync()) d,
    ...args.where((a) => !a.startsWith('--')),
  ];
  var changed = 0;
  for (final root in roots) {
    for (final file in _dartFiles(root)) {
      final path = file.path.replaceAll(r'\', '/');
      final source = file.readAsStringSync();
      final (:text, :notes) = repoint(path, source);
      for (final n in notes) {
        stdout.writeln('$path: $n');
      }
      if (text == source) continue;
      changed++;
      stdout.writeln('$path${write ? '' : ' (would change)'}');
      if (write) file.writeAsStringSync(text);
    }
  }
  stdout.writeln('$changed files');
}

Iterable<File> _dartFiles(String root) =>
    Directory(root)
        .listSync(recursive: true)
        .whereType<File>()
        .where(
          (f) =>
              f.path.endsWith('.dart') &&
              !f.path.contains('${Platform.pathSeparator}.dart_tool'),
        );

final _directive = RegExp(
  r'''^(import|export)\s+(['"])([^'"]+)\2([^;]*);[ \t]*\n''',
  multiLine: true,
);

/// [source] of the file at [path] (relative to `engine/app/`) with its imports
/// repointed, and what is left for a person.
({String text, List<String> notes}) repoint(String path, String source) {
  final inLib = path.startsWith('lib/') ? path.substring('lib/'.length) : null;
  final module = inLib == null ? null : zoneOf(inLib)?.module;
  final notes = <String>[];
  var needsContract = false;
  final text = source.replaceAllMapped(_directive, (m) {
    final [kind!, quote!, uri!, rest!] = m.groups([1, 2, 3, 4]);
    final target = _targetOf(path, uri);
    if (target == null) return m[0]!;
    final now = movedFiles[target] ?? target;
    if (module == null ||
        now == 'module_sdk.dart' ||
        zoneOf(now)?.module == module) {
      if (now == target) return m[0]!;
      return '$kind $quote${_uriOf(path, uri, now)}$quote$rest;\n';
    }
    if (kind == 'export' || RegExp(r'\bas\b|\bif\b').hasMatch(rest)) {
      notes.add('left for you: ${m[0]!.trim()}');
      return m[0]!;
    }
    needsContract = true;
    return '';
  });
  return (text: needsContract ? _withContract(text) : text, notes: notes);
}

/// The file of `lib/` that [uri] names in the file at [path], relative to
/// `lib/`; `null` for another package.
String? _targetOf(String path, String uri) {
  if (uri.startsWith('package:oblik/')) {
    return uri.substring('package:oblik/'.length);
  }
  if (uri.contains(':')) return null;
  final target = normalizePath('${_folder(path)}/$uri');
  return target.startsWith('lib/') ? target.substring('lib/'.length) : null;
}

String _folder(String path) =>
    path.contains('/') ? path.substring(0, path.lastIndexOf('/')) : '.';

/// The URI of [target] in the file at [path], relative or of the package as
/// [old] was.
String _uriOf(String path, String old, String target) {
  if (old.startsWith('package:')) return 'package:oblik/$target';
  final from = _folder(path).split('/');
  final to = 'lib/$target'.split('/');
  var same = 0;
  while (same < from.length && same < to.length - 1 && from[same] == to[same]) {
    same++;
  }
  return [
    for (var i = same; i < from.length; i++) '..',
    ...to.sublist(same),
  ].join('/');
}

/// [text] with the import of the contract among its package imports, in the
/// order of the alphabet.
String _withContract(String text) {
  if (text.contains("'$contractImport'")) return text;
  const line = "import '$contractImport';\n";
  Match? before;
  Match? firstRelative;
  for (final m in _directive.allMatches(text)) {
    final uri = m[3]!;
    if (uri.startsWith('dart:') ||
        (uri.startsWith('package:') && uri.compareTo(contractImport) < 0)) {
      before = m;
    } else {
      firstRelative ??= m;
    }
  }
  if (before == null) {
    final at = firstRelative?.start ?? 0;
    return text.replaceRange(at, at, firstRelative == null ? '$line\n' : line);
  }
  final gap = before[3]!.startsWith('dart:') ? '\n' : '';
  return text.replaceRange(before.end, before.end, '$gap$line');
}
