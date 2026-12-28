import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/module_sdk.dart';

import 'regforms_calendar.dart';
import 'regforms_models.dart';

/// What a module's panel on a regulated form package receives: the
/// organization, the form and its period, the document the form is made for
/// (`null` for a period form) and how to switch the package to «Звітний новий»
/// ([switchToNewReport], which does nothing if the package is locked or the
/// form has no such state).
final class RegformContext {
  const RegformContext({
    required this.org,
    required this.form,
    required this.period,
    required this.switchToNewReport,
    this.docId,
  });

  final String org;
  final RegForm form;
  final RegPeriod period;
  final String? docId;
  final VoidCallback switchToNewReport;
}

/// What a module adds to the package of its form: a strip above the package's
/// actions, after the server's notes ([banner]; `null` if this package has
/// none), and what it requests again once «Завантажити XML» has recorded the
/// file in the journal ([afterExport]).
final class RegformPanel {
  const RegformPanel({this.banner, this.afterExport});

  final Widget? Function(RegformContext ctx)? banner;
  final void Function(WidgetRef ref, RegformContext ctx)? afterExport;
}

/// Module panels on a regulated form package: `regformPanel.on(form.module, …)`
/// registers one for the forms of one module (`RegForm.module`, `vat` for the
/// VAT return). The package panel reads [regformPanelsOf] and imports no
/// module.
const regformPanel = Slot<RegformPanel>('regforms.panel');

/// The panels of [modules] for the forms of [module], in the order of the
/// modules (`edition/client/lib/modules.dart`).
List<RegformPanel> regformPanelsOf(ActiveModules modules, String module) =>
    modules.of(regformPanel, module);

/// Where a remark of a package leads: a page of the module that gave the remark
/// (the comparatives of the balance sheet).
final class RegformRemedy {
  const RegformRemedy({required this.label, required this.location});

  final String label;
  final String Function(RegformContext ctx) location;
}

/// The page that corrects a remark of a package:
/// `regformRemedy.on(<code of the remark>, …)`. «Перевірка» shows it as a
/// button beside the remark.
const regformRemedy = Slot<RegformRemedy>('regforms.remedy');

/// The page for the remark of [code]; `null` if no module of [modules] has one.
RegformRemedy? regformRemedyOf(ActiveModules modules, String? code) =>
    code == null ? null : modules.of(regformRemedy, code).firstOrNull;

/// The tax calendar of a module whose taxes are lines of «Календар звітності»
/// ([RegCalendarLine.own]): the organizations it is for ([applies]), its name
/// ([label]) and its page ([location]), which Enter opens on such a line.
final class OwnTaxCalendar {
  const OwnTaxCalendar({
    required this.applies,
    required this.label,
    required this.location,
  });

  final bool Function(OrgProfile profile) applies;
  final String label;
  final String location;
}

/// The tax calendars of the modules; «Календар звітності» reads
/// [ownTaxCalendarOf] and imports no module.
const ownTaxCalendar = Slot<OwnTaxCalendar>('regforms.ownTaxCalendar');

/// The tax calendar of the organization with [profile]; `null` if no module
/// has one for it.
OwnTaxCalendar? ownTaxCalendarOf(ActiveModules modules, OrgProfile profile) =>
    modules.of(ownTaxCalendar).where((c) => c.applies(profile)).firstOrNull;
