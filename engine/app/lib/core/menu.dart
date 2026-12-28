// What the menu of the session offers (`meta.sections`): the sections of the
// active organization and what the signed-in user may view. The navigation, the
// section pages, the panels that hide without a right and the modules read it;
// which section a page belongs to is in `features/sections`.
import 'dart:async';
import 'dart:convert';

import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'json.dart';
import 'models/catalog.dart';
import 'models/org_profile.dart';
import 'models/sections.dart';
import 'providers.dart';
import 'reload_on_changes.dart';
import 'session.dart';
import 'signed_in_user.dart';
import 'ui_prefs.dart';

/// Profile of the active organization (decides the visible sections).
final orgProfileProvider = Provider<OrgProfile>(
  (ref) => OrgProfile.of(ref.watch(activeOrganizationProvider).value),
);

/// The day the menu is asked for when the working period is still ahead: its
/// last day, so the sections of a status that starts in it (a registration for
/// VAT from January) are there to prepare it. `null` is today, for the current
/// period and every past one: a past status keeps its journals in the menu by
/// the documents they hold.
final menuDayProvider = Provider<String?>((ref) {
  final period = ref.watch(workingPeriodProvider);
  final ahead = period.fromIso.compareTo(ref.watch(businessTodayProvider)) > 0;
  return ahead ? period.toIso : null;
});

/// The active organization's business sections (`meta.sections {org, all?, on?}`),
/// sorted by `order`. The server owns the layout: every section, group and
/// item, including module processors, is declared by its owner. The menu
/// received last is kept in the [KeyValueStore] ([savedSectionsProvider]).
final sectionsProvider = FutureProvider<List<SectionInfo>>((ref) async {
  // The roles changed (a row `access` of `changes.since`): the server
  // filters the menu by them («Зміна прав під час роботи»).
  reloadOnChanges(ref, (c) => c.isAccess);
  CatalogItem? org;
  try {
    org = await ref.watch(activeOrganizationFutureProvider);
  } on Object {
    // If the organizations cannot be read (the server is unreachable, or the
    // roles do not allow reading them), the database menu is requested without
    // an organization profile: what the user may open is still decided by the
    // server, and the top bar reports the organization error.
    org = null;
  }
  final showAll = ref.watch(
    interfacePrefsProvider.select((p) => p.showAllSections),
  );
  final base = ref.watch(sessionBaseProvider);
  final day = ref.watch(menuDayProvider);
  // The menu is the user's own: the server omits what their roles do not allow
  // them to see.
  final user = ref.watch(currentUserProvider)?.id;
  final rpc = ref.watch(rpcProvider);
  final result = await rpc.call('meta.sections', {
    if (org?.id != null) 'org': org!.id,
    if (showAll) 'all': true,
    if (org?.id != null) 'on': ?day,
  });
  final list = parseSections(result);
  unawaited(
    ref
        .read(keyValueStoreProvider)
        .setString(
          SavedSections.storeKey,
          SavedSections(
            base: base,
            user: user,
            org: org?.id,
            all: showAll,
            sections: result,
          ).encode(),
        ),
  );
  return list;
});

/// The sections of a `meta.sections` answer, sorted by `order`.
List<SectionInfo> parseSections(Object? result) => [
  for (final s in asJsonList(result, 'meta.sections'))
    SectionInfo.fromJson(asJsonMap(s)),
]..sort((a, b) => a.order.compareTo(b.order));

/// The last received menu (`meta.sections` as the server sent it) with what it
/// was requested for: the database, the user, the organization and «Показати
/// всі розділи». Stored per viewer in the [KeyValueStore] (one menu, the last).
/// One user's menu is never drawn for another, because the server omits what
/// each one's roles do not allow them to see.
class SavedSections {
  const SavedSections({
    required this.base,
    this.user,
    required this.org,
    required this.all,
    required this.sections,
  });

  /// Key of the [KeyValueStore].
  static const storeKey = 'sections.menu';

  /// The saved menu, `null` when there is none or it cannot be read.
  static SavedSections? decode(String? raw) {
    if (raw == null) return null;
    try {
      final r = JsonReader(asJsonMap(jsonDecode(raw), storeKey));
      return SavedSections(
        base: r.stringOr('base', ''),
        user: r.optString('user'),
        org: r.optString('org'),
        all: r.boolOr('all', false),
        sections: r.list('sections'),
      );
    } on Object {
      // A menu from an older client, or a damaged value, counts as none.
      return null;
    }
  }

  final String base;

  /// The signed-in user the menu belongs to (`null` if nobody is signed in).
  final String? user;
  final String? org;
  final bool all;
  final Object? sections;

  String encode() => jsonEncode({
    'base': base,
    'user': user,
    'org': org,
    'all': all,
    'sections': sections,
  });
}

/// The menu saved for the open database, the active organization and the
/// «Показати всі розділи» mode: drawn while [sectionsProvider] loads or when
/// the server cannot be reached, so the navigation keeps its sections (the
/// pages show the error). Empty if nothing matching was saved.
final savedSectionsProvider = Provider<List<SectionInfo>>((ref) {
  final saved = SavedSections.decode(
    ref.watch(keyValueStoreProvider).getString(SavedSections.storeKey),
  );
  final org = ref.watch(activeOrganizationProvider).value?.id;
  final showAll = ref.watch(
    interfacePrefsProvider.select((p) => p.showAllSections),
  );
  if (saved == null ||
      saved.base != ref.watch(sessionBaseProvider) ||
      saved.user != ref.watch(currentUserProvider)?.id ||
      saved.org != org ||
      saved.all != showAll) {
    return const [];
  }
  try {
    return parseSections(saved.sections);
  } on Object {
    return const [];
  }
});

/// What the navigation shows now: the server's menu, otherwise the last saved
/// one, otherwise nothing (the panel, `SideNavigation`, shows loading or the
/// error).
final navSectionsProvider = Provider<List<SectionInfo>>(
  (ref) =>
      ref.watch(sectionsProvider).value ?? ref.watch(savedSectionsProvider),
);

/// Sections the organization uses, in navigation order (Alt+1…9 follow
/// it).
final visibleSectionsProvider = Provider<List<SectionInfo>>(
  (ref) => [
    for (final s in ref.watch(navSectionsProvider))
      if (s.visible) s,
  ],
);

/// What the signed-in user may view ([MenuAccess]): the menu of every section
/// of the active organization (`meta.sections {org, all: true}`; with «Показати
/// всі розділи» it is the menu itself), so a section the organization does not
/// use still tells what the user may open. It follows role changes
/// (`reloadOnChanges`: a row `access`). `null` means the menu could not be
/// read: then nothing is hidden by it, and the server still rejects what the
/// user may not do.
final menuAccessProvider = FutureProvider<MenuAccess?>((ref) async {
  reloadOnChanges(ref, (c) => c.isAccess);
  ref.watch(sessionBaseProvider);
  final showAll = ref.watch(
    interfacePrefsProvider.select((p) => p.showAllSections),
  );
  try {
    if (showAll) return MenuAccess(await ref.watch(sectionsProvider.future));
    ref.watch(currentUserProvider);
    CatalogItem? org;
    try {
      org = await ref.watch(activeOrganizationFutureProvider);
    } on Object {
      // If the organizations cannot be read, the menu of every section,
      // requested without an organization profile, still says what the user may
      // view.
      org = null;
    }
    final result = await ref.watch(rpcProvider).call('meta.sections', {
      if (org?.id != null) 'org': org!.id,
      'all': true,
    });
    return MenuAccess(parseSections(result));
  } on Object {
    return null;
  }
});

/// Whether [object] is currently shown according to [menuAccessProvider]: not
/// while the user's menu is loading (so a panel the user has no right to does
/// not flash), and always if the menu could not be read.
bool menuShows(WidgetRef ref, MenuObject object) =>
    menuShowsOf(ref.watch(menuAccessProvider))(object);

/// [menuShows] for a response of [menuAccessProvider] that is already watched
/// (a layout callback must not watch).
///
/// While the menu is being re-read for another user, database or organization
/// (a reload: something it watches changed, or `reloadClientState` ran after a
/// login), the old menu is not this user's, so nothing is shown by it until the
/// new one arrives (otherwise the dashboard of a user without the right would
/// request the key balances going by the previous user's menu). A refresh of
/// the same menu (a row `access` of `changes.since`) keeps it shown.
bool Function(MenuObject object) menuShowsOf(AsyncValue<MenuAccess?> access) {
  if (access.isReloading) return (_) => false;
  if (!access.hasValue) return (_) => access.hasError;
  final value = access.value;
  return (object) => value?.shows(object) ?? true;
}

/// The [types] the user may view, for an explicit `doc.list` filter (the server
/// rejects the whole call if it names a type the user cannot view). All of them
/// if the menu could not be read.
Future<List<String>> viewableDocumentTypes(
  Ref ref,
  Iterable<String> types,
) async {
  final access = await ref.watch(menuAccessProvider.future);
  return access?.viewableDocuments(types) ?? types.toList();
}
