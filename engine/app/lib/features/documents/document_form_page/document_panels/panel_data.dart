import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../../../core/models/models.dart';
import '../../../../core/providers.dart';
import '../../../../core/reload_on_changes.dart';
import 'panel_doc.dart';

final docMovementsProvider = FutureProvider.autoDispose
    .family<DocMovements, PanelKey>(
      (ref, key) => ref.watch(apiProvider).docMovements(key.id),
    );

final docRelatedProvider = FutureProvider.autoDispose
    .family<RelatedForest, PanelKey>((ref, key) {
      // A related document opened from the tree and posted, one made on the
      // basis of this one: its state and its row are here on the way back.
      reloadOnChanges(ref, (c) => c.isDocument);
      return ref.watch(apiProvider).docRelated(key.id);
    });

/// A page of «ще N…» of «Пов'язані документи»: the documents of [group]
/// under the document [node] after the first [offset] ones.
typedef RelatedPageKey = ({
  PanelKey panel,
  String node,
  RelatedGroup group,
  int offset,
});

/// The next documents of a group cut by the server (`links.group.list`);
/// read again with the tree they belong to.
final docRelatedPageProvider = FutureProvider.autoDispose
    .family<RelatedPage, RelatedPageKey>((ref, key) async {
      await ref.watch(docRelatedProvider(key.panel).future);
      return ref
          .watch(apiProvider)
          .docRelatedExpand(
            key.panel.id,
            node: key.node,
            group: key.group,
            offset: key.offset,
          );
    });

final docVersionsProvider = FutureProvider.autoDispose
    .family<List<DocVersion>, PanelKey>(
      (ref, key) => ref.watch(apiProvider).docVersions(key.id),
    );

AsyncValue<DocMovements>? movementsOf(WidgetRef ref, PanelDoc doc) {
  final key = doc.movementsKey;
  return key == null ? null : ref.watch(docMovementsProvider(key));
}
