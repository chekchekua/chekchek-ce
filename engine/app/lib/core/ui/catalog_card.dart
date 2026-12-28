import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../models/models.dart';

/// What a picker or reference field asks to open: a catalog item's card in a
/// dialog over the form.
///
/// * [id]: an existing item (Ctrl+Shift+F4 in a reference field); `null`
///   creates a new one from `catalog.new`;
/// * [org]: the organization of the picker's form (not the active one, as for a
///   document of another organization);
/// * [choice]: the field's context; its strict conditions fill the new item;
/// * [initialName]: the text typed in the picker's search;
/// * [isGroup]: a new group (a picker of groups);
/// * [subtype]: the type of a new item of a subtyped catalog (an object of
///   «Проєкт» created from its field).
typedef CatalogCardRequest = ({
  String type,
  String? id,
  String? org,
  ChoiceRequest? choice,
  String? initialName,
  bool isGroup,
  String? subtype,
});

/// Opens the card for [request] and returns the item saved in it (`null`:
/// closed without saving anything).
typedef CatalogCardOpener = Future<CatalogItem?> Function(
  BuildContext context,
  CatalogCardRequest request,
);

/// The card dialog of `features/catalogs`, passed to the `core/ui` pickers
/// (which cannot import features). With `null` there is no card and pickers do
/// not offer «Створити» (a picker shown on its own, as in some tests).
final catalogCardOpenerProvider = Provider<CatalogCardOpener?>((ref) => null);

/// Opens the card of the item [id] of catalog [type] over the page, for a
/// screen of a module that refers to the item; completes when it is closed.
/// Nothing opens where there is no card ([catalogCardOpenerProvider]).
Future<void> openCatalogItem(
  BuildContext context,
  WidgetRef ref, {
  required String type,
  required String id,
}) async {
  await ref.read(catalogCardOpenerProvider)?.call(context, (
    type: type,
    id: id,
    org: null,
    choice: null,
    initialName: null,
    isGroup: false,
    subtype: null,
  ));
}

/// Opens «Історія змін» of the item [id] of catalog [type] over the page and
/// completes when it is closed: with the item if an earlier version was
/// restored. [title] names the item («Працівник: …»).
typedef CatalogHistoryOpener = Future<CatalogItem?> Function(
  BuildContext context, {
  required String type,
  required String id,
  required String title,
});

/// The history dialog of `features/history`, passed to the screens of the
/// modules (which import only the core). `null` where there is no history (a
/// screen shown on its own, as in some tests).
final catalogHistoryOpenerProvider = Provider<CatalogHistoryOpener?>(
  (ref) => null,
);

/// Opens the document [id] (its form, over the current page) and completes when
/// it is closed. Runs on Ctrl+Shift+F4 (and on F4 in a read-only field) of a
/// field that references a document.
typedef DocumentOpener = Future<void> Function(BuildContext context, String id);

/// The document form of `features/documents`, passed to the `core/ui` reference
/// fields (which cannot import features). With `null` the fields do not open
/// documents (a field shown on its own, as in some tests).
final documentOpenerProvider = Provider<DocumentOpener?>((ref) => null);
