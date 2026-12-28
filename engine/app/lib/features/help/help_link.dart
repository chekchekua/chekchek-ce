import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/models/models.dart';
import '../../core/providers.dart';
import '../../core/routes.dart';
import '../../core/ui/help_topic/help_topic.dart';
import 'help_markdown.dart';
import 'help_models.dart';
import 'help_source.dart';

/// Page id and heading anchor of the help.
typedef HelpTarget = ({String page, String? anchor});

bool _hasAnchor(HelpPageMeta p, String anchor) =>
    p.headings.any((h) => h.anchor == anchor);

String _norm(String s) => headingSlug(s);

/// The module whose help pages describe [module]: the module itself when a page
/// of [index] is its «home» (lists it first), otherwise a module of the same
/// «Звіти» group that has such a page ([ModuleInfo.reportGroup] of
/// `system.info.get`). So the financial statements are described with the
/// closing and the report builder with the core, matching where their reports
/// are listed. Without [modules], it is the module itself.
String helpAreaOf(
  String module,
  List<HelpPageMeta> index,
  List<ModuleInfo> modules,
) {
  bool hasHome(String m) => index.any((p) => p.modules.firstOrNull == m);
  if (hasHome(module)) return module;
  final group = modules.where((m) => m.code == module).firstOrNull?.reportGroup;
  if (group == null) return module;
  return modules
          .where(
            (m) =>
                m.code != module && m.reportGroup == group && hasHome(m.code),
          )
          .firstOrNull
          ?.code ??
      module;
}

/// Whether [page] describes the objects of [module] (the automatic
/// appendices): a page of no module describes all, otherwise one that lists
/// the module or its help area ([helpAreaOf]).
bool helpPageCovers(HelpPageMeta page, String module, String area) =>
    page.modules.isEmpty ||
    page.modules.contains(module) ||
    page.modules.contains(area);

/// Finds the help target of [topic] in [index] (`GET /help/index.json`).
/// [section] is the business section the user is in: among several pages, the
/// one of that section wins. [modules] (`system.info.get`) tell the help area
/// of a module ([helpAreaOf]). Returns `null` when no page describes the topic.
HelpTarget? resolveHelpTarget(
  List<HelpPageMeta> index,
  HelpTopic topic, {
  String? section,
  List<ModuleInfo> modules = const [],
}) {
  if (index.isEmpty) return null;
  List<HelpPageMeta> preferSection(Iterable<HelpPageMeta> pages) {
    final list = pages.toList();
    if (section == null) return list;
    return [
      ...list.where((p) => p.section == section),
      ...list.where((p) => p.section != section),
    ];
  }

  // A module's page: first the one that lists it as its first module (its
  // «home»), then any page that lists it. Summary pages (print forms, regulated
  // forms, platform) list many modules and come last.
  List<HelpPageMeta> moduleCandidates(String? module) {
    if (module == null || module.isEmpty) return const [];
    // Pages of the module's area count too (the statements are described with
    // the closing, [helpAreaOf]).
    final area = helpAreaOf(module, index, modules);
    // Core reports and catalogs (ОСВ, контрагенти…) are described on the page
    // of the section they are opened from, not on a single module page; the
    // same applies to those of the engine's area (the report builder).
    if (area == 'engine') return const [];
    bool listed(String? m) => m == module || m == area;
    final home = index.where((p) => listed(p.modules.firstOrNull));
    final others = index.where(
      (p) => p.modules.any(listed) && !listed(p.modules.firstOrNull),
    );
    return [
      ...preferSection(home),
      ...others.where((p) => p.modules.length <= 3),
    ];
  }

  HelpTarget? atHeading(
    List<HelpPageMeta> pages,
    String? label,
    String groupAnchor,
  ) {
    if (label != null && label.isNotEmpty) {
      final slug = _norm(label);
      for (final p in pages) {
        final h = p.headings.where((h) => _norm(h.text) == slug).firstOrNull;
        if (h != null) return (page: p.id, anchor: h.anchor);
      }
    }
    final p = pages.firstOrNull;
    if (p == null) return null;
    return (
      page: p.id,
      anchor: _hasAnchor(p, groupAnchor) ? groupAnchor : null,
    );
  }

  switch (topic) {
    case DocumentHelpTopic(:final type, :final module):
      final anchor = 'doc-$type';
      final holder = preferSection(index.where((p) => _hasAnchor(p, anchor)))
          .firstOrNull;
      if (holder != null) return (page: holder.id, anchor: anchor);
      final page = moduleCandidates(module).firstOrNull;
      return page == null ? null : (page: page.id, anchor: null);
    case ReportHelpTopic(:final module, :final label):
      return atHeading(moduleCandidates(module), label, 'звіти');
    case CatalogHelpTopic(:final module, :final label):
      return atHeading(moduleCandidates(module), label, 'довідники');
    case PageHelpTopic(:final page, :final anchor):
      final p = index.where((p) => p.id == page).firstOrNull;
      if (p == null) return null;
      return (
        page: p.id,
        anchor: anchor != null && _hasAnchor(p, anchor) ? anchor : null,
      );
  }
}

/// Help location of [topic]: the resolved page when the index is loaded,
/// otherwise a location the help viewer resolves itself once it loads
/// (`/help?anchor=doc-…&section=…`).
String helpLocationFor(
  List<HelpPageMeta>? index,
  HelpTopic topic, {
  String? section,
  List<ModuleInfo> modules = const [],
}) {
  if (index != null) {
    final t = resolveHelpTarget(
      index,
      topic,
      section: section,
      modules: modules,
    );
    if (t != null) {
      return AppRoutes.help(t.page, anchor: t.anchor, section: section);
    }
  }
  return helpLocationUnresolved(topic, section: section);
}

/// [HelpLocator] of [helpLocatorProvider]: resolves a topic in the help index
/// and with the modules of the server, as they are when the help is opened.
HelpLocator helpLocatorOf(Ref ref) =>
    (topic, {section}) => helpLocationFor(
      ref.read(helpIndexProvider).value,
      topic,
      section: section,
      modules: ref.read(systemInfoProvider).value?.modules ?? const [],
    );
