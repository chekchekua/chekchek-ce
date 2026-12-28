import 'dart:async';

import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/models/sections.dart';
import '../../core/providers.dart';
import '../../core/routes.dart';

/// The section highlighted in the navigation, set by section pages and by the
/// shell after each page. It survives a page reload (F5), so a page that does
/// not identify its section («Усі документи») keeps the section the user was
/// working in.
final lastSectionProvider = NotifierProvider<LastSectionNotifier, String>(
  LastSectionNotifier.new,
);

class LastSectionNotifier extends Notifier<String> {
  /// Key in the [KeyValueStore] (per viewer, not per database).
  static const storeKey = 'sections.lastSection';

  @override
  String build() =>
      ref.read(keyValueStoreProvider).getString(storeKey) ?? 'main';

  void set(String code) {
    if (code == state) return;
    state = code;
    unawaited(ref.read(keyValueStoreProvider).setString(storeKey, code));
  }
}

/// One page of [SectionTrail].
class SectionTrailEntry {
  SectionTrailEntry(this.location, this.from);

  /// Full location with the query.
  final String location;

  /// Section highlighted when the user came to the page.
  final String? from;

  /// Section highlighted on the page.
  String? section;

  /// Whether the user has come back to the page (from a page opened on top of
  /// it). Its section then stays as it was, regardless of the closed page's
  /// stale topic.
  bool returned = false;
}

/// The pages the user went through, newest last. A page opened from another one
/// is highlighted by the section the user came from, and going back to a page
/// (closing the page opened on top of it) restores that page's section. Without
/// this, closing a «Реєстрація вхідної ПН» opened from a «Надходження товарів»
/// would leave «ПДВ» highlighted.
class SectionTrail {
  SectionTrail() {
    observer = _TrailObserver(this);
  }

  static const _max = 64;

  final _entries = <SectionTrailEntry>[];

  /// Whether a page was closed since the last new location. If so, the next
  /// location is a return to one of the pages below.
  bool _closed = false;

  /// Observes the page navigator ([createRouter]) to tell closing a page (back,
  /// Esc, «Закрити») from opening one.
  late final NavigatorObserver observer;

  /// Returns the entry of [location]; called on every build of the shell. A new
  /// page starts an entry that remembers the section of the page before it
  /// ([current] after a reload). After a page is closed, going back to the page
  /// it was opened from counts as a return, and that page gets its own entry
  /// back.
  SectionTrailEntry visit(String location, {String? current}) {
    final top = _entries.lastOrNull;
    if (top != null && top.location == location) return top;
    final closed = _closed;
    _closed = false;
    if (closed &&
        _entries.length >= 2 &&
        _entries[_entries.length - 2].location == location) {
      _entries.removeLast();
      return _entries.last..returned = true;
    }
    final entry = SectionTrailEntry(location, top?.section ?? current);
    _entries.add(entry);
    if (_entries.length > _max) _entries.removeAt(0);
    return entry;
  }

  /// A page (not a dialog) was closed.
  void closed() => _closed = true;

  /// Forgets every page (another database was opened).
  void clear() {
    _entries.clear();
    _closed = false;
  }
}

class _TrailObserver extends NavigatorObserver {
  _TrailObserver(this.trail);

  final SectionTrail trail;

  @override
  void didPop(Route<dynamic> route, Route<dynamic>? previousRoute) {
    // Dialogs and menus are routes too, but not pages of the router.
    if (route.settings is! Page) return;
    // A page the user closes (back, Esc, «Закрити») pops before the shell sees
    // the new location. Pages dropped by a `go` to another address pop while
    // the navigator rebuilds, after the shell has already seen the address, so
    // that is not a return.
    if (SchedulerBinding.instance.schedulerPhase ==
        SchedulerPhase.persistentCallbacks) {
      return;
    }
    trail.closed();
  }
}

/// The [SectionTrail] of this session.
final sectionTrailProvider = Provider<SectionTrail>((ref) => SectionTrail());

/// The section a location belongs to, or `null` if the location does not tell
/// (the last visited section then stays highlighted).
///
/// [from] is the section the user came from: a document journal, catalog or
/// report that this section lists stays in it («Регістри обліку» opened from
/// «Звітність» highlights «Звітність», not «Продаж», which lists the preset
/// «Відомість 3.1»). Otherwise a document goes to the first section that lists
/// its type and a catalog to «Довідники». A report goes to the section whose
/// preset its parameters match, then to [from] if it lists the report, then to
/// the section that lists it without a preset, then to «Звітність».
String? sectionOfLocation(Uri uri, List<SectionInfo> sections, {String? from}) {
  final segments = uri.pathSegments.where((s) => s.isNotEmpty).toList();
  if (segments.isEmpty) return 'main';
  final first = segments.first;
  final origin = sections.where((s) => s.visible && s.code == from).firstOrNull;

  switch (first) {
    case 'section':
      return segments.length > 1 ? segments[1] : null;
    case 'closing':
      return 'closing';
    case 'settings':
      // A tab of «Налаштування» that a section item opens belongs to that
      // section: «Норми законодавства» to «Довідники», «Курси валют» to «Банк і
      // каса». A norm card (`/settings/norms/<код>`) counts as the list of
      // norms. Any other tab belongs to «Адміністрування».
      final tab = segments.length > 1 && segments[1] == 'norms'
          ? Uri.parse(AppRoutes.norms)
          : uri;
      return _sectionOfScreen(tab, sections, origin, exact: true) ?? 'admin';
    case 'admin':
    case 'api-docs':
      return 'admin';
    case 'setup':
      return 'main';
    case 'help':
      // The help lies over the screen it was opened from (F1, «?», a link of
      // «Можливості програми»), so it belongs to no section and the section the
      // user came from stays highlighted. «Можливості програми» of
      // «Адміністрування» opens `/help` too, which without this rule would
      // highlight «Адміністрування» for `/help?q=281`, though not for
      // `/help/sales`.
      return null;
    case 'accounts':
      // The chart of accounts is a catalog.
      return 'catalogs';
    case 'documents':
      if (segments.length == 1) {
        final type = uri.queryParameters['type'];
        // «Усі документи»: keep the section the user came from.
        if (type == null) return null;
        return sectionOfDocumentType(type, sections, from: from);
      }
      if (segments.length == 3 && segments[1] == 'new') {
        return sectionOfDocumentType(segments[2], sections, from: from);
      }
      return null;
    case 'catalogs':
      // A catalog list or item: the section the user came from when it
      // places the catalog, else «Довідники».
      if (segments.length == 1) return 'catalogs';
      if (origin != null && origin.containsCatalog(segments[1])) {
        return origin.code;
      }
      return 'catalogs';
    case 'reports':
      if (segments.length == 1) return 'reporting';
      return _sectionOfReport(
        segments[1],
        uri.queryParameters,
        sections,
        origin,
      );
    default:
      return _sectionOfScreen(uri, sections, origin);
  }
}

/// The section of a special screen (`/hr/staffing`, `/statements`, `/vat`,
/// `/regforms?module=vat`): the one whose processor opens it
/// (`SectionItem.route`), preferring the section the user came from. Without it
/// the menu would keep the section of the previous page («Кадри» not
/// highlighted on the personnel screens).
///
/// A processor opens the screen if its route has the location's path and every
/// parameter of the route's query has the same value in the location
/// (`/vat?tab=sea` opens `/vat?tab=sea&period=…`). A processor with more such
/// parameters is a closer match (`/regforms?module=vat` over `/regforms`). A
/// location that no processor opens this way (`/vat` itself) goes to the
/// sections whose processors have its path, unless [exact] is set. Then only a
/// shown item that opens it counts (the tabs of `/settings`, whose path many
/// items share).
String? _sectionOfScreen(
  Uri uri,
  List<SectionInfo> sections,
  SectionInfo? origin, {
  bool exact = false,
}) {
  final candidates = [
    ?origin,
    for (final s in sections)
      if (s.visible) s,
  ];
  // How closely the processors of [s] that open the location match: the largest
  // number of matched parameters, or `null` if none opens it.
  int? closeness(SectionInfo s) {
    int? best;
    for (final i in s.items) {
      if (exact && !i.visible) continue;
      final route = i.kind == MenuItemKind.processor ? i.route : null;
      final target = route == null ? null : Uri.tryParse(route);
      if (target == null || target.path != uri.path) continue;
      final query = target.queryParameters;
      if (query.entries.any((e) => uri.queryParameters[e.key] != e.value)) {
        continue;
      }
      if (best == null || query.length > best) best = query.length;
    }
    return best;
  }

  int? closest;
  for (final s in candidates) {
    final c = closeness(s);
    if (c != null && (closest == null || c > closest)) closest = c;
  }
  if (closest != null) {
    return candidates.firstWhere((s) => closeness(s) == closest).code;
  }
  if (exact) return null;
  bool hasPath(SectionInfo s) => s.items.any(
    (i) =>
        i.kind == MenuItemKind.processor &&
        i.route != null &&
        Uri.tryParse(i.route!)?.path == uri.path,
  );
  return candidates.where(hasPath).firstOrNull?.code;
}

/// Section of a document form or journal of [type]: the section the user
/// came from when it places the type, else the first one that does.
String? sectionOfDocumentType(
  String type,
  List<SectionInfo> sections, {
  String? from,
}) {
  String? fallback;
  for (final s in sections) {
    if (!s.visible || !s.containsDocument(type)) continue;
    if (s.code == from) return s.code;
    fallback ??= s.code;
  }
  return fallback;
}

String _sectionOfReport(
  String code,
  Map<String, String> query,
  List<SectionInfo> sections,
  SectionInfo? origin,
) {
  bool presetMatches(SectionItem i) =>
      i.params.isNotEmpty &&
      i.params.entries.every((e) => query[e.key] == e.value?.toString());
  bool places(SectionInfo s, bool Function(SectionItem i) test) => s.items.any(
    (i) => i.kind == MenuItemKind.report && i.code == code && test(i),
  );
  // A preset opened from a section page («Відомість 3.1» of «Продаж»).
  if (origin != null && places(origin, presetMatches)) return origin.code;
  final preset = sections
      .where((s) => s.visible && places(s, presetMatches))
      .firstOrNull;
  if (preset != null) return preset.code;
  if (origin != null && origin.containsReport(code)) return origin.code;
  final plain = sections
      .where((s) => s.visible && places(s, (i) => i.params.isEmpty))
      .firstOrNull;
  return plain?.code ?? 'reporting';
}
