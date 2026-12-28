// The parts of a module's changes to an open form (`core/screen_edits.dart`)
// that a document form and a catalog item card share: the words of the strip
// over the form, the paths of the values and the choice check of a reference.
import '../format/plural.dart';
import '../json.dart';
import '../models/models.dart';
import '../prepared_values.dart';
import '../row_shift.dart';
import '../rpc/rpc_exception.dart';
import 'ledger_api.dart';

/// «Помічник заповнив 2 поля», «Помічник прибрав 1 рядок», «Помічник заповнив 2
/// поля й прибрав 1 рядок»; without [by] (`ScreenEdits.by`), «Заповнено 2 поля».
String assistedText(String? by, int count, {int removed = 0}) {
  final fields = counted(count, 'поле', 'поля', 'полів');
  final rows = counted(removed, 'рядок', 'рядки', 'рядків');
  if (removed == 0) {
    return by == null ? 'Заповнено $fields' : '$by заповнив $fields';
  }
  if (count == 0) return by == null ? 'Прибрано $rows' : '$by прибрав $rows';
  return by == null
      ? 'Заповнено $fields, прибрано $rows'
      : '$by заповнив $fields й прибрав $rows';
}

/// The path of a reference in the notation of the server: `counterparty`,
/// `goods[0].item`, `address.country`.
String refPath(List<Object> path) {
  final out = StringBuffer();
  for (final step in path) {
    if (step is int) {
      out.write('[$step]');
    } else {
      if (out.isNotEmpty) out.write('.');
      out.write(step);
    }
  }
  return out.toString();
}

/// The [marks] of a form after its rows [removed] are gone, in order.
Set<String> marksAfterRemovals(
  Set<String> marks,
  List<({String table, int row})> removed,
) {
  var out = marks;
  for (final (:table, :row) in removed) {
    out = RowShift.removed(table, row).follow(out).toSet();
  }
  return out;
}

/// The [refs] after the row [row] of [table] is removed, as [RowShift.removed] does
/// for the paths.
List<RefSlot> refsAfterRemoval(List<RefSlot> refs, String table, int row) => [
  for (final r in refs)
    if (r.path case [final String t, final int at, ...final rest]
        when t == table)
      if (at == row)
        ...const <RefSlot>[]
      else
        (
          path: at < row ? r.path : [t, at - 1, ...rest],
          field: r.field,
          id: r.id,
          place: r.place,
        )
    else
      r,
];

/// The choice query of the field [field] of the form, in [row] of [table] for a
/// column.
typedef ChoiceOf = ChoiceRequest Function({
  required String field,
  String? table,
  JsonMap? row,
});

/// Whether the field of [r] offers its item: the query of the field's picker
/// and typed search (`catalog.list` with the field's choice, opened on the
/// item: `around`) lists it. [values] are the header with the table parts, or
/// the data of a card, as the server returned them. `null` means it was not
/// asked: the value is no longer there (a link cleared it), it is a reference to
/// a document (`doc.list` finds no document by its id) or a part of a composite
/// value, the client cannot tell its type, or the server does not describe the
/// field for a choice (`1001`). Throws if the server fails to answer.
Future<bool?> refOffered(
  LedgerApi api,
  RefSlot r, {
  required JsonMap values,
  required ChoiceOf choiceOf,
  FieldMeta Function(FieldMeta field, JsonMap container)? resolve,
}) async {
  final path = r.path;
  final slot = valueSlot(values, path);
  if (slot == null || slot.$1[slot.$2] != r.id) return null;
  final (container, _) = slot;
  final String? table;
  final JsonMap? row;
  switch (path) {
    case [final String _]:
      (table, row) = (null, null);
    case [final String t, final int _, final String _]:
      (table, row) = (t, container);
    default:
      return null;
  }
  final field = resolve?.call(r.field, container) ?? r.field;
  final type = field.refType;
  if (type == null || field.isDocumentRef) return null;
  try {
    final page = await api.catalogList(
      type: type,
      around: r.id,
      limit: 1,
      choice: choiceOf(field: field.name, table: table, row: row),
    );
    return page.items.any((i) => i.id == r.id);
  } on RpcException catch (error) {
    if (error.code < 0) rethrow;
    return null;
  }
}
