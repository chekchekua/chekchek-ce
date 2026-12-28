import '../../../core/api/assisted_edits.dart';
import '../../../core/api/ledger_api.dart';
import '../../../core/api/ref_texts.dart';
import '../../../core/json.dart';
import '../../../core/models/models.dart';
import '../../../core/prepared_values.dart';
import '../../../core/row_shift.dart';
import '../../../core/rpc/rpc_exception.dart';
import '../../../core/screen_edits.dart';
import '../../../core/validation/validation_errors.dart';
import 'catalog_item_data.dart';
import 'catalog_tables.dart';

/// The card's [item] with a module's changes and the server's answer to them,
/// ready to put into the form.
final class EditedCatalogItem {
  const EditedCatalogItem({
    required this.item,
    required this.paths,
    required this.removed,
    this.followed = const {},
    this.notices = const [],
  });

  final CatalogItem item;

  /// The values set, by the card's paths: a field (`edrpou`, `name`), a cell
  /// (`bankAccounts[0].iban`).
  final List<String> paths;

  /// The rows removed, in order.
  final List<({String table, int row})> removed;

  /// The values the server's links cleared or filled after these.
  final Set<String> followed;

  /// What the server says about them.
  final List<ServerNotice> notices;
}

/// Either the changed item or why nothing changes.
typedef CatalogEditsAnswer = ({
  EditedCatalogItem? edited,
  ScreenEditResult? refused,
});

/// Applies a module's [edits] to the card's [item] as if the user had typed
/// them, the way a document form does (`applyDocumentEdits`). The caller puts
/// the answer into the card; nothing is saved.
///
/// 1. The card as a whole must be editable ([whyCatalogNotEditable]).
/// 2. Every change is checked against the description of its field: «Код»,
///    «Назва», a field or a table part of the type exists and is shown, the
///    field may be changed (not calculated, not read-only by the type or by the
///    server's state), and the value has the shape of its kind
///    ([PreparedValues]). A row is added with the defaults of its fields, as Ins
///    adds one, and removed as Del removes it.
/// 3. The changed paths go to `choice.links.calculate`, the call a value typed
///    in the card makes: the server clears and fills the dependent fields.
/// 4. A value is rejected if the list of its field does not hold it
///    ([_notOffered]), a reference if the links cleared it or its field does not
///    offer it ([refOffered]). The names of the references come from the server
///    ([nameRefs]).
///
/// Any rejection rejects the whole set, and all rejections are listed.
/// [choiceOf] gives the choice request of the card with the item's data
/// (the form, the organization); [opened] is that of [catalogItemWithLinks].
Future<CatalogEditsAnswer> catalogItemWithEdits(
  LedgerApi api,
  CatalogTypeMeta meta,
  CatalogItem item,
  ScreenEdits edits, {
  required ChoiceRequest Function(CatalogItem item, String field) choiceOf,
  required FieldStates opened,
}) async {
  CatalogEditsAnswer refuse(ScreenEditResult why) =>
      (edited: null, refused: why);
  if (whyCatalogNotEditable(item) case final why?) {
    return refuse(ScreenEditResult.whole(ScreenEditCode.notEditable, why));
  }
  final draft = _EditedCard(meta, item);
  for (final p in edits.unknown) {
    draft.refuse(p, ScreenEditCode.unknownPath, 'Зміну «$p» не розпізнано');
  }
  edits.edits.forEach(draft.take);
  draft.checkShown();
  if (draft.refusals.isNotEmpty) {
    return refuse(ScreenEditResult.refused(draft.refusals));
  }
  var next = draft.item;
  final changed = [
    for (final p in draft.paths)
      if (p != 'code') p,
  ];
  final followed = <String>{};
  var notices = const <ServerNotice>[];
  try {
    if (changed.isNotEmpty && !item.isGroup) {
      final links = await _links(
        api,
        next,
        changed,
        choiceOf(next, ''),
        previous: draft.previous,
      );
      notices = links.notices;
      for (final c in links.changes) {
        followed.add(c.path.startsWith('data.') ? c.path.substring(5) : c.path);
      }
      next = catalogItemWithLinks(next, links, opened: opened);
    }
    final notOffered = _notOffered(meta, next, draft);
    if (notOffered.isNotEmpty) {
      return refuse(ScreenEditResult.refused(notOffered));
    }
    final refused = await _refusedRefs(
      api,
      next,
      draft.refs,
      notices,
      choiceOf: choiceOf,
    );
    if (refused.isNotEmpty) return refuse(ScreenEditResult.refused(refused));
    final data = deepCopyMap(next.data);
    final unnamed = await nameRefs(api, data, draft.refs);
    if (unnamed.isNotEmpty) {
      return refuse(
        ScreenEditResult.refused([
          for (final line in unnamed)
            ScreenEditRefusal(
              path: '',
              code: ScreenEditCode.invalidValue,
              message: line,
            ),
        ]),
      );
    }
    next = next.copyWith(data: data);
  } on RpcException catch (error) {
    return refuse(_rejected(error));
  } on Object {
    return refuse(
      ScreenEditResult.whole(
        ScreenEditCode.failed,
        'Сервер не відповів — нічого не змінено, спробуйте ще раз',
      ),
    );
  }
  return (
    edited: EditedCatalogItem(
      item: next,
      paths: draft.paths,
      removed: draft.removed,
      followed: followed,
      notices: notices,
    ),
    refused: null,
  );
}

/// Why the card accepts no changes from a module; `null` if it does.
String? whyCatalogNotEditable(CatalogItem item) {
  if (item.deletionMark) return 'Елемент позначено на вилучення';
  final whole = item.fieldStates.stateOf('');
  if (whole.isReadOnly || !item.availableActions.isEnabled('edit')) {
    final reason = whole.hint ?? item.availableActions.reasonOf('edit');
    return reason == null
        ? 'Картку відкрито лише для перегляду'
        : 'Картку відкрито лише для перегляду: $reason';
  }
  return null;
}

/// [item] with the answer [links] of `choice.links.calculate`: the values the
/// links cleared or filled (the item's `code` and `name` among them) and the
/// states they set for the new values (an employee's name is read-only while an
/// individual is chosen). A new card keeps the values of the field it was
/// created from, [opened] ([FieldStates.offeredWithin]).
CatalogItem catalogItemWithLinks(
  CatalogItem item,
  ChoiceLinks links, {
  required FieldStates opened,
}) {
  if (links.changes.isEmpty && links.fieldStates.isEmpty) return item;
  final standard = {
    for (final c in links.changes)
      if (c.path == 'code' || c.path == 'name') c.path: c.value,
  };
  return item.copyWith(
    data: applyChoiceChanges(item.data, [
      for (final c in links.changes)
        if (!standard.containsKey(c.path)) c,
    ]),
    fieldStates: item.fieldStates.withStates(
      item.isNew ? links.fieldStates.offeredWithin(opened) : links.fieldStates,
    ),
    code: standard.containsKey('code')
        ? standard['code']?.toString() ?? ''
        : null,
    name: standard.containsKey('name')
        ? standard['name']?.toString() ?? ''
        : null,
  );
}

/// `choice.links.calculate` for [item] after the change of [changed]; nothing
/// with an older server that has no such method (saving checks the conditions).
Future<ChoiceLinks> _links(
  LedgerApi api,
  CatalogItem item,
  List<String> changed,
  ChoiceRequest choice, {
  required JsonMap previous,
}) async {
  try {
    return await api.choiceLinks(
      (
        form: choice.form,
        field: choice.field,
        table: choice.table,
        org: choice.org,
        date: choice.date,
        values: {...item.data, 'code': item.code, 'name': item.name},
        row: choice.row,
      ),
      changed,
      previous: previous,
      id: item.id,
    );
  } on RpcException catch (e) {
    if (e.code == RpcErrorCode.methodNotFound) return const ChoiceLinks();
    rethrow;
  }
}

/// The values that the lists of their fields do not hold or show disabled, by
/// the states after the links: the user could not choose them (a contract of
/// purchase in the card opened from the field of a sale).
List<ScreenEditRefusal> _notOffered(
  CatalogTypeMeta meta,
  CatalogItem item,
  _EditedCard draft,
) {
  final refused = <ScreenEditRefusal>[];
  for (final f in meta.fields) {
    final value = item.data[f.name];
    if (!draft.paths.contains(f.name) ||
        value == null ||
        value == draft.previous[f.name]) {
      continue;
    }
    final view = item.fieldStates.viewOf(f, item.data);
    final offered = view.options;
    final disabled = view.disabledOptions?['$value'];
    if (disabled == null && (offered == null || offered.contains('$value'))) {
      continue;
    }
    final label = f.enumLabel(value) ?? '$value';
    refused.add(
      ScreenEditRefusal(
        path: f.name,
        code: ScreenEditCode.invalidValue,
        message: disabled == null
            ? 'Значення «$label» поле «${f.label}» у цій картці не пропонує'
            : 'Значення «$label» поля «${f.label}» вибрати не можна: $disabled',
      ),
    );
  }
  return refused;
}

/// The references that the links did not keep or that their fields do not
/// offer.
Future<List<ScreenEditRefusal>> _refusedRefs(
  LedgerApi api,
  CatalogItem item,
  List<RefSlot> refs,
  List<ServerNotice> notices, {
  required ChoiceRequest Function(CatalogItem item, String field) choiceOf,
}) async {
  final offered = await Future.wait([
    for (final r in refs)
      refOffered(
        api,
        r,
        values: item.data,
        choiceOf: ({required field, table, row}) {
          final base = choiceOf(item, field);
          return (
            form: base.form,
            field: field,
            table: table,
            org: base.org,
            date: base.date,
            values: item.data,
            row: row,
          );
        },
      ),
  ]);
  final refused = <ScreenEditRefusal>[];
  for (final (i, r) in refs.indexed) {
    final slot = valueSlot(item.data, r.path);
    final kept = slot != null && slot.$1[slot.$2] == r.id;
    if (kept && offered[i] != false) continue;
    final path = refPath(r.path);
    final notice = notices
        .where((n) => n.field == path || n.field == 'data.$path')
        .firstOrNull;
    refused.add(
      ScreenEditRefusal(
        path: path,
        code: ScreenEditCode.referenceFiltered,
        message:
            notice?.line ??
            'Значення ${r.place} не підходить за умовами вибору',
      ),
    );
  }
  return refused;
}

/// What a rejected call says about the changes.
ScreenEditResult _rejected(RpcException error) {
  if (error.code < 0) {
    return ScreenEditResult.whole(
      ScreenEditCode.failed,
      'Сервер не відповів — нічого не змінено, спробуйте ще раз',
    );
  }
  if (error.isForbidden) {
    return ScreenEditResult.whole(ScreenEditCode.notEditable, error.message);
  }
  final fields = ValidationErrors.of(
    error,
    form: ValidationForm.catalogItem,
  ).all;
  return ScreenEditResult.refused([
    if (fields.isEmpty)
      ScreenEditRefusal(
        path: '',
        code: ScreenEditCode.invalidValue,
        message: error.message,
      ),
    for (final f in fields)
      ScreenEditRefusal(
        path: f.fieldPath ?? '',
        code: ScreenEditCode.invalidValue,
        message: f.message,
      ),
  ]);
}

/// The item with the changes put into it, before the server has seen them: what
/// is rejected is recorded with its reason.
class _EditedCard {
  _EditedCard(this.meta, this.item) : _before = item;

  final CatalogTypeMeta meta;
  final CatalogItem _before;

  /// The item with the accepted changes.
  CatalogItem item;

  final refusals = <ScreenEditRefusal>[];
  final paths = <String>[];
  final removed = <({String table, int row})>[];
  List<RefSlot> refs = const [];

  /// The values the changed fields had: a field still filled from the object
  /// chosen before follows the new one.
  JsonMap get previous => {
    for (final p in paths)
      if (!p.contains('[')) p: ?_before.data[p],
  };

  void refuse(String path, ScreenEditCode code, String message) =>
      refusals.add(ScreenEditRefusal(path: path, code: code, message: message));

  /// Puts one change into [item] or records why it is rejected.
  void take(ScreenEdit edit) {
    final p = parseScreenEditPath(edit.path);
    switch (edit.op) {
      case ScreenEditOp.removeRow:
        final table = _table(edit.path, p?.field == null ? p?.table : null);
        if (table != null) _removeRow(edit.path, table, p!.row!);
      case ScreenEditOp.addRow:
        final table = _table(edit.path, p?.table == null ? p?.field : null);
        if (table != null) _addRow(edit.path, table, edit.value);
      case ScreenEditOp.set:
        final name = p?.field;
        if (p == null || name == null) {
          refuse(
            edit.path,
            ScreenEditCode.unknownPath,
            'Поля «${edit.path}» немає',
          );
        } else if (p.table case final t?) {
          final table = _table(edit.path, t);
          if (table != null) {
            _setCell(edit.path, table, p.row!, name, edit.value);
          }
        } else if (name == 'code' || name == 'name') {
          _setStandard(name, edit.value);
        } else {
          _setField(name, edit.value);
        }
    }
  }

  /// The table part [name], which must exist, be shown for the item and be
  /// editable; `null` if it is rejected.
  TableMeta? _table(String path, String? name) {
    final table = name == null || item.isGroup ? null : meta.table(name);
    if (table == null || !item.fieldStates.isTableShown(table.name)) {
      refuse(
        path,
        ScreenEditCode.unknownPath,
        'Табличної частини «$path» у довідника «${meta.label}» немає',
      );
      return null;
    }
    if (catalogTableReadOnly(table) ||
        item.fieldStates.isTableReadOnly(table.name)) {
      refuse(
        path,
        ScreenEditCode.readOnlyField,
        'Табличну частину «${table.label}» змінювати не можна',
      );
      return null;
    }
    return table;
  }

  bool _hasRow(String path, TableMeta table, int row) {
    if (row < catalogTableRows(item.data, table.name).length) return true;
    refuse(
      path,
      ScreenEditCode.unknownPath,
      'Рядка ${row + 1} у табличній частині «${table.label}» немає',
    );
    return false;
  }

  void _removeRow(String path, TableMeta table, int row) {
    if (!_hasRow(path, table, row)) return;
    item = item.copyWith(
      data: withCatalogRowRemoved(item.data, table.name, row),
      fieldStates: item.fieldStates.withoutRowsOf(table.name),
    );
    final kept = RowShift.removed(table.name, row).follow(paths);
    paths
      ..clear()
      ..addAll(kept);
    refs = refsAfterRemoval(refs, table.name, row);
    removed.add((table: table.name, row: row));
  }

  void _addRow(String path, TableMeta table, Object? given) {
    if (given is! Map) {
      refuse(
        path,
        ScreenEditCode.invalidValue,
        'Новий рядок табличної частини «${table.label}» має бути об\'єктом '
        'полів',
      );
      return;
    }
    final index = catalogTableRows(item.data, table.name).length;
    final row = <String, Object?>{
      for (final f in table.fields)
        if (f.defaultValue != null) f.name: f.defaultValue,
    };
    for (final MapEntry(:key, :value) in asJsonMap(given).entries) {
      if (key.contains(r'$')) continue;
      final cell = '${table.name}[$index].$key';
      final f = table.fields.where((f) => f.name == key).firstOrNull;
      if (f == null) {
        refuse(
          cell,
          ScreenEditCode.unknownPath,
          'Поля «$key» у табличній частині «${table.label}» немає',
        );
        continue;
      }
      if (f.computed || f.readOnly) {
        refuse(
          cell,
          ScreenEditCode.readOnlyField,
          'Поле «${f.label}» табличної частини «${table.label}» заповнює '
          'програма',
        );
        continue;
      }
      final place =
          'поля «${f.label}» у рядку ${index + 1} табличної частини '
          '«${table.label}»';
      if (_value(f, value, [table.name, index, key], cell, place)
          case final v?) {
        row[key] = v.$1;
        paths.add(cell);
      }
    }
    item = item.copyWith(
      data: withCatalogRowInserted(item.data, table.name, index, row),
      fieldStates: item.fieldStates.withoutRowsOf(table.name),
    );
  }

  void _setCell(
    String path,
    TableMeta table,
    int row,
    String name,
    Object? value,
  ) {
    if (!_hasRow(path, table, row)) return;
    final f = table.fields.where((f) => f.name == name).firstOrNull;
    if (f == null) {
      refuse(
        path,
        ScreenEditCode.unknownPath,
        'Поля «$name» у табличній частині «${table.label}» немає',
      );
      return;
    }
    if (f.computed ||
        f.readOnly ||
        item.fieldStates.isCellReadOnly(table.name, row, name)) {
      refuse(
        path,
        ScreenEditCode.readOnlyField,
        'Поле «${f.label}» у рядку ${row + 1} табличної частини '
        '«${table.label}» змінювати не можна',
      );
      return;
    }
    final place =
        'поля «${f.label}» у рядку ${row + 1} табличної частини '
        '«${table.label}»';
    if (_value(f, value, [table.name, row, name], path, place) case final v?) {
      item = item.copyWith(
        data: withCatalogCell(item.data, table.name, row, name, v.$1),
      );
      paths.add('${table.name}[$row].$name');
    }
  }

  /// Sets «Код» or «Назва».
  void _setStandard(String name, Object? value) {
    final label = name == 'code' ? meta.codeLabel : meta.nameLabel;
    final fixed = name == 'code' ? item.internalCode : _nameComputed;
    if (fixed || item.fieldStates.stateOf(name).isReadOnly) {
      refuse(
        name,
        ScreenEditCode.readOnlyField,
        'Поле «$label» змінювати не можна',
      );
      return;
    }
    if (value != null && value is! String) {
      refuse(
        name,
        ScreenEditCode.invalidValue,
        'Значення поля «$label» має бути текстом',
      );
      return;
    }
    final text = (value as String?) ?? '';
    item = name == 'code'
        ? item.copyWith(code: text, warnings: item.warningsWithout(name))
        : item.copyWith(name: text, warnings: item.warningsWithout(name));
    paths.add(name);
  }

  bool get _nameComputed => meta.nameComputed && !item.isGroup;

  void _setField(String name, Object? value) {
    final f = item.isGroup
        ? null
        : meta.fields.where((f) => f.name == name).firstOrNull;
    if (f == null) {
      refuse(
        name,
        ScreenEditCode.unknownPath,
        'Поля «$name» у довідника «${meta.label}» немає',
      );
      return;
    }
    if (f.computed || item.fieldStates.viewOf(f, item.data).meta.readOnly) {
      refuse(
        name,
        ScreenEditCode.readOnlyField,
        'Поле «${f.label}» змінювати не можна',
      );
      return;
    }
    if (_value(f, value, [name], name, 'поля «${f.label}»') case final v?) {
      // The texts the server showed for the old value do not apply to the new
      // one.
      final data = deepCopyMap(item.data)
        ..removeWhere((k, _) => k.startsWith('$name\$'));
      data[name] = v.$1;
      item = item.copyWith(data: data, warnings: item.warningsWithout(name));
      paths.add(name);
    }
  }

  /// Rejects the values of fields the card does not show, judged with all the
  /// changes in place: one change may show the field of another.
  void checkShown() {
    final states = item.fieldStates.outdated;
    for (final p in paths) {
      final f = meta.fields.where((f) => f.name == p).firstOrNull;
      if (f == null || states.viewOf(f, item.data).visible) continue;
      refuse(
        p,
        ScreenEditCode.readOnlyField,
        'Поле «${f.label}» зараз не показується',
      );
    }
  }

  /// Takes the value of [f] from [v] by the only rule for values from outside;
  /// `null` if it is rejected (the rejection is already recorded).
  (Object?,)? _value(
    FieldMeta f,
    Object? v,
    List<Object> at,
    String path,
    String place,
  ) {
    final walk = PreparedValues();
    final taken = walk.takeFields(
      {f.name: v},
      fields: [f],
      owner: '',
      what: 'Значення',
    );
    if (walk.notAccepted.isNotEmpty) {
      refuse(path, ScreenEditCode.invalidValue, walk.notAccepted.first);
      return null;
    }
    refs = [
      ...refs,
      for (final r in walk.refs)
        (
          path: [...at, ...r.path.skip(1)],
          field: r.field,
          id: r.id,
          place: place,
        ),
    ];
    return (taken[f.name],);
  }
}
