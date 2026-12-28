import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'models/models.dart';
import 'providers.dart';
import 'reload_on_changes.dart';
import 'session_epoch.dart';

/// What the external services of the database added to the forms (`ext.list`),
/// kept for the session: a form opens without waiting for it again. A service
/// that declares other fields, or one switched on or off, brings a change of
/// the feed, and the list is read again.
final extDefinitionsProvider = FutureProvider.autoDispose<List<ExtDefinition>>((
  ref,
) {
  keepForSession(ref);
  reloadOnChanges(
    ref,
    (c) => c.kind == AuditEntity.service || c.kind == AuditEntity.user,
  );
  return ref.watch(apiProvider).extDefinitions();
});

/// The catalog [type] as its card shows it: with the fields of the external
/// services after its own. The card does not wait for them: they appear in it
/// when the server answers.
final catalogCardMetaProvider = Provider.autoDispose
    .family<AsyncValue<CatalogTypeMeta?>, String>((ref, type) {
      final added = ref.watch(extDefinitionsProvider).value ?? const [];
      return ref
          .watch(catalogTypeProvider(type))
          .whenData((m) => m == null ? null : added.extendCatalog(m));
    });
