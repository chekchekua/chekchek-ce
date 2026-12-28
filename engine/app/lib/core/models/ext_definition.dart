import '../json.dart';
import 'meta.dart';
import 'server_enums.g.dart';

/// The keys of the values of external services begin with it:
/// `ext.<service>.<field>` in a header, a row and the data of a card
/// (backend `platform/ext/values.rs`).
const serviceFieldPrefix = 'ext.';

/// Whether [name] is the key of a field that an external service declared.
bool isServiceField(String name) => name.startsWith(serviceFieldPrefix);

/// [data] of a card without the values of the services, in its rows too: a copy
/// starts without them, because they describe the original (the server does
/// the same for a copied document, `values::drop_values`).
JsonMap withoutServiceValues(JsonMap data) => {
  for (final MapEntry(:key, :value) in data.entries)
    if (!isServiceField(key))
      key: value is List
          ? [
              for (final row in value)
                row is Map ? withoutServiceValues(asJsonMap(row)) : row,
            ]
          : value,
};

/// A field of an external service: its place ([table], or the header / the
/// card without it) and its metadata, the same as of any other field, so the
/// forms draw it, move the keyboard through it and check it as their own.
class ExtFieldMeta {
  const ExtFieldMeta({required this.meta, this.table});

  final FieldMeta meta;

  /// The table part whose rows hold the field.
  final String? table;
}

/// A button of an external service on the form of a document
/// (`webhook.action.run`).
class ExtActionMeta {
  const ExtActionMeta({
    required this.service,
    required this.serviceName,
    required this.code,
    required this.label,
  });

  final String service;
  final String serviceName;
  final String code;
  final String label;
}

/// What one external service adds to one document type or catalog
/// (`ext.list … items[]`).
class ExtDefinition {
  const ExtDefinition({
    required this.service,
    required this.targetKind,
    required this.target,
    this.active = true,
    this.fields = const [],
    this.actions = const [],
  });

  factory ExtDefinition.fromJson(JsonMap json) {
    final r = JsonReader(json);
    final service = r.requireString('service');
    final name = r.stringOr('serviceName', service);
    final active = r.boolOr('active', false);
    return ExtDefinition(
      service: service,
      active: active,
      targetKind: ExtTargetKind.parse(r.optString('targetKind')),
      target: r.stringOr('target', ''),
      fields: [
        for (final f in r.mapList('fields'))
          _field(f, service: service, serviceName: name, active: active),
      ],
      actions: [
        for (final a in r.mapList('actions').map(JsonReader.new))
          ExtActionMeta(
            service: service,
            serviceName: name,
            code: a.requireString('code'),
            label: a.stringOr('label', a.requireString('code')),
          ),
      ],
    );
  }

  /// The code of the service.
  final String service;

  /// The service is on.
  final bool active;

  /// `null` for a target this client does not know.
  final ExtTargetKind? targetKind;

  /// The code of the document type or of the catalog.
  final String target;
  final List<ExtFieldMeta> fields;
  final List<ExtActionMeta> actions;

  static ExtFieldMeta _field(
    JsonMap json, {
    required String service,
    required String serviceName,
    required bool active,
  }) {
    final r = JsonReader(json);
    final code = r.requireString('code');
    final kind = JsonReader(r.mapOr('kind'));
    return ExtFieldMeta(
      table: r.optString('table'),
      meta: FieldMeta(
        name: '$serviceFieldPrefix$service.$code',
        label: r.stringOr('label', code),
        kind: fieldKindOf(kind.optString('type')),
        refType: kind.optString('catalog'),
        enumValues: [
          for (final v in kind.mapList('values').map(JsonReader.new))
            EnumValue(
              value: v.requireString('code'),
              label: v.stringOr('label', v.requireString('code')),
            ),
        ],
        // The values of a service that is off stay in the documents, to read.
        readOnly: !active,
        hint: active
            ? 'Поле сервісу «$serviceName»'
            : 'Сервіс «$serviceName» вимкнено, поле лише для читання',
      ),
    );
  }
}

/// The definitions for one form, by its kind and its type.
extension ExtDefinitionsOf on Iterable<ExtDefinition> {
  Iterable<ExtDefinition> of(ExtTargetKind kind, String target) =>
      where((d) => d.targetKind == kind && d.target == target);

  /// The type of a document with the fields the services added after its own.
  /// Without such fields it is [meta] itself.
  DocumentTypeMeta extendDocument(DocumentTypeMeta meta) {
    final added = [
      for (final d in of(ExtTargetKind.document, meta.code)) ...d.fields,
    ];
    if (added.isEmpty) return meta;
    List<FieldMeta> at(String? table) => [
      for (final f in added)
        if (f.table == table) f.meta,
    ];
    return meta.withFields(
      fields: [...meta.fields, ...at(null)],
      tables: [
        for (final t in meta.tables)
          if (at(t.name) case final extra when extra.isNotEmpty)
            t.withFields([...t.fields, ...extra])
          else
            t,
      ],
    );
  }

  /// The catalog with the fields the services added to its card.
  CatalogTypeMeta extendCatalog(CatalogTypeMeta meta) {
    final added = [
      for (final d in of(ExtTargetKind.catalog, meta.code))
        for (final f in d.fields) f.meta,
    ];
    return added.isEmpty ? meta : meta.withFields([...meta.fields, ...added]);
  }

  /// The buttons of the services on the form of the document type [type]. The
  /// server refuses the action of a service that is off, so the form does not
  /// offer it.
  List<ExtActionMeta> actionsOf(String type) => [
    for (final d in of(ExtTargetKind.document, type))
      if (d.active) ...d.actions,
  ];
}

/// The answer of a service to a button (`webhook.action.run`): nothing is
/// written, the form takes the values and the user saves.
class ServiceAnswer {
  const ServiceAnswer({
    this.message,
    this.header = const {},
    this.tables = const {},
    this.draft,
  });

  factory ServiceAnswer.fromJson(JsonMap json) {
    final r = JsonReader(json);
    final patch = JsonReader(r.optMap('patch') ?? const {});
    return ServiceAnswer(
      message: r.optString('message'),
      header: patch.optMap('header') ?? const {},
      tables: _tables(patch),
      draft: r.optMap('draft'),
    );
  }

  static Map<String, List<JsonMap>> _tables(JsonReader r) => {
    for (final name in (r.optMap('tables') ?? const {}).keys)
      name: JsonReader(r.optMap('tables')!).mapList(name),
  };

  final String? message;

  /// The new header values; `null` clears a field.
  final JsonMap header;

  /// The new rows of whole table parts.
  final Map<String, List<JsonMap>> tables;

  /// The body of a document the service proposes: `{type, header, tables}`.
  final JsonMap? draft;

  bool get changesForm => header.isNotEmpty || tables.isNotEmpty;
}
