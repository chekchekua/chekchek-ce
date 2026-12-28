import 'dart:convert';
import 'dart:io';

import '../ui/actions/app_commands.dart';
import '../ui/system_open_io.dart';
import '../ui/temp_folder_io.dart';

/// Opens the reconciliation printout of a regulated form: on a desktop the
/// same as [printHtml], the HTML goes to the default browser.
Future<String> openPrintout(String html) => printHtml(html);

/// Writes [html] to a temporary file and opens it with the desktop's
/// default handler ([openWithDefaultApp]). The file is in a folder of its own
/// inside the [privateTempFolder] of the print forms: other users of the
/// computer cannot read it, and the next printout does not replace one that the
/// browser still shows.
Future<String> printHtml(
  String html, {
  Future<bool> Function(String path) launch = openWithDefaultApp,
}) async {
  final dir = await (await privateTempFolder('print')).createTemp('report-');
  final file = File('${dir.path}${Platform.pathSeparator}report.html');
  await file.writeAsString(html, encoding: utf8, flush: true);
  if (await launch(file.path)) {
    return 'Друкована форма відкрита в браузері — надрукуйте її '
        '(${AppCommands.hint(AppCommands.print)})';
  }
  return 'Друковану форму збережено: ${file.path}. Відкрийте її в браузері '
      'і надрукуйте (${AppCommands.hint(AppCommands.print)})';
}
