// The generator of the typed client of a module: the calls of the methods it
// names in its `server_api.yaml` and the models of their answers and of the
// lists they send.
//
// Input: the OpenRPC document of `rpc.discover`, the same one
// `tool/server_enums/generate.dart` reads. What a schema becomes:
//
// | schema                                     | Dart                          |
// |--------------------------------------------|-------------------------------|
// | a named object, an inline one in a field   | a class with `fromJson`       |
// | a closed list `server_enums.g.dart` has    | its enum                      |
// | another closed list                        | the type of its values        |
// | a string with the pattern of a decimal     | `Decimal`, never `double`     |
// | `format: date`, `date-time`, a month       | `CalendarDate`, `DateTime`, `Period` |
// | `additionalProperties`                     | `Map<String, T>`              |
// | a schema that says nothing, a union        | `Object?`                     |
//
// A field outside `required` and a value that may be `null` are nullable; there
// are no defaults. A JSON number with a fraction fails the generation: the
// server sends decimals as strings. The answers are read by
// `lib/core/api/answer.dart`, so a mismatch names the method and the field.
//
// `test/architecture/server_api_test.dart` compares the committed files with
// the result of this function for the current document, byte for byte.
library;

import 'package:yaml/yaml.dart';

import '../dart_text.dart';
import '../server_enums/generate.dart';

/// The name of the declaration of a module, in the folder of its client.
const declarationName = 'server_api.yaml';

/// The schemas the program has a model of by hand, because its own widgets show
/// them: the Dart class with `fromJson(JsonMap)`.
const coreModels = <String, String>{
  'Diagnostic': 'Diagnostic',
  'FieldWarning': 'ServerNotice',
};

/// The declaration of a module: the generated file [out] (from the folder of
/// the client), the [prefix] of the names (`Statements`), and the methods in
/// order. A method with `false` is a command whose answer the module does not
/// read: its call gives no value.
typedef ApiDeclaration = ({
  String out,
  String prefix,
  Map<String, bool> methods,
});

/// Reads the text of a `server_api.yaml`:
///
/// ```yaml
/// out: lib/features/statements/statements_server.g.dart
/// prefix: Statements
/// methods:
///   - statements.package.get
/// commands:                     # the answer is not read
///   - statements.approve
/// ```
ApiDeclaration parseDeclaration(String text) {
  final y = loadYaml(text);
  if (y is! YamlMap) throw const FormatException('$declarationName: no map');
  for (final key in y.keys) {
    if (!const {'out', 'prefix', 'methods', 'commands'}.contains(key)) {
      throw FormatException('$declarationName: unknown key «$key»');
    }
  }
  String word(String key) => switch (y[key]) {
    final String s when s.isNotEmpty => s,
    _ => throw FormatException('$declarationName: no «$key»'),
  };
  List<String> names(String key) => [
    for (final m in (y[key] as YamlList?) ?? const <Object?>[]) '$m',
  ];
  final methods = <String, bool>{};
  for (final (key, read) in const [('methods', true), ('commands', false)]) {
    for (final m in names(key)) {
      if (methods.containsKey(m)) {
        throw FormatException('$declarationName: «$m» twice');
      }
      methods[m] = read;
    }
  }
  return (out: word('out'), prefix: word('prefix'), methods: methods);
}

/// What the generator gives: the text of the file and the places that the
/// document leaves undescribed ([untyped]).
typedef GeneratedApi = ({String text, List<String> untyped});

/// The file of [declaration] for [doc].
GeneratedApi generateServerApi(
  Map<String, Object?> doc,
  ApiDeclaration declaration,
) => _Generator(doc, declaration).run();

/// How a schema is written in Dart: the [type] without `?`, whether the value
/// may be `null`, the expression that reads it and the one that writes `v`
/// (`null`: the value goes as it is).
typedef _Type = ({
  String type,
  bool nullable,
  String read,
  String Function(String v)? write,
});

/// A class to write: its fields in the order of the schema.
typedef _Model = ({
  String name,
  String? description,
  List<({String key, String dart, _Type type, bool required, String? doc})>
  fields,
});

/// The pattern of a decimal in a string (`kernel::schema`, the figures of the
/// modules): an optional minus, digits, an optional fraction.
final _decimal = RegExp(
  r'^\^-\?\\d(?:\+|\{1,\d+\})\(\\\.\\d(?:\+|\{1,\d+\})\)\?\$$',
);

/// The pattern of a month (`Period` of the kernel).
const _month = r'^\d{4}-(0[1-9]|1[0-2])$';

/// The names of the shared parts of the compaction: not declarations.
final _sharedPart = RegExp(r'^[A-Za-z]+:');

/// The words a field or a parameter cannot take.
const _reserved = {
  'assert', 'break', 'case', 'catch', 'class', 'const', 'continue', //
  'default', 'do', 'else', 'enum', 'extends', 'false', 'final', 'finally',
  'for', 'if', 'in', 'is', 'new', 'null', 'rethrow', 'return', 'super',
  'switch', 'this', 'throw', 'true', 'try', 'var', 'void', 'while', 'with',
  'hashCode', 'runtimeType', 'toString', 'noSuchMethod', 'toJson',
};

String _upper(String s) => '${s[0].toUpperCase()}${s.substring(1)}';
String _lower(String s) => '${s[0].toLowerCase()}${s.substring(1)}';

/// The Dart name of the key [key] (`article$` is a name in Dart as it is).
String _name(String key) {
  final clean = key.replaceAll(RegExp(r'[^A-Za-z0-9_$]'), '_');
  final name = RegExp(r'^[0-9]').hasMatch(clean) ? 'v$clean' : clean;
  return _reserved.contains(name) ? '${name}_' : name;
}

String? _text(Object? v) => v is String && v.trim().isNotEmpty ? v : null;

class _Generator {
  _Generator(this.doc, this.declaration) {
    final components = doc['components'];
    schemas = switch (components) {
      {'schemas': final Map<String, Object?> s} => s,
      _ => throw const FormatException('no components.schemas in the document'),
    };
    for (final MapEntry(key: dart, value: e) in inlineEnums.entries) {
      for (final at in [e.at, ...e.also]) {
        inline[at] = dart;
      }
    }
  }

  final Map<String, Object?> doc;
  final ApiDeclaration declaration;
  late final Map<String, Object?> schemas;

  /// Place → the enum the client names for the inline list there.
  final inline = <String, String>{};

  /// Dart name → what it was made of, so one name never means two things.
  final made = <String, String>{};
  final models = <_Model>[];
  final inputs = <_Model>[];
  final untyped = <String>[];

  GeneratedApi run() {
    final calls = StringBuffer();
    final names = StringBuffer();
    for (final MapEntry(key: method, value: read)
        in declaration.methods.entries) {
      final m = methodOf(doc, method);
      if (m == null) {
        throw FormatException('$declarationName: no method «$method»');
      }
      final name = _callName(method);
      names.writeln('  static const $name = ${dartString(method)};');
      calls
        ..writeln()
        ..write(_call(method, name, m, read: read));
    }
    models.sort((a, b) => a.name.compareTo(b.name));
    inputs.sort((a, b) => a.name.compareTo(b.name));
    final p = declaration.prefix;
    final out = StringBuffer()
      ..writeln(
        '// GENERATED by tool/server_api.dart from rpc.discover '
        '(docs/api/openrpc.json)',
      )
      ..writeln('// for the methods of $declarationName. Do not edit:')
      ..writeln('// cd engine/app && dart run tool/server_api.dart')
      ..writeln('// dart format off')
      ..writeln('library;')
      ..writeln()
      ..writeln("import 'package:oblik/module_sdk.dart';")
      ..writeln()
      ..writeln('/// The names of the methods the module calls.')
      ..writeln('abstract final class ${p}Methods {')
      ..write(names)
      ..writeln('}')
      ..writeln()
      ..writeln('/// The calls of the methods.')
      ..writeln('extension type const ${p}Server(Rpc rpc) {')
      ..write(calls.toString().substring(1))
      ..writeln('}');
    for (final m in inputs) {
      out
        ..writeln()
        ..write(_class(m, input: true));
    }
    for (final m in models) {
      out
        ..writeln()
        ..write(_class(m, input: false));
    }
    return (text: out.toString(), untyped: untyped);
  }

  /// `statements.package.get` → `packageGet`; a method of another namespace
  /// keeps it (`regforms.documents.export` → `regformsDocumentsExport`).
  String _callName(String method) {
    final words = method.split('.');
    final own = words.length > 1 && words.first == _lower(declaration.prefix);
    final rest = own ? words.sublist(1) : words;
    return _name(_lower(rest.map(_upper).join()));
  }

  String _call(
    String method,
    String name,
    Map<String, Object?> m, {
    required bool read,
  }) {
    final params = [
      for (final p
          in (m['params'] as List<Object?>? ?? const [])
              .cast<Map<String, Object?>>())
        (
          key: p['name']! as String,
          dart: _name(p['name']! as String),
          required: p['required'] == true,
          type: _type(
            p['schema'],
            'param $method ${p['name']}',
            const [],
            '${declaration.prefix}${_upper(name)}${_upper(_name(p['name']! as String))}',
            input: true,
          ),
        ),
    ];
    final out = StringBuffer();
    if (_text(m['summary']) case final s?) out.write(dartDoc('  ', s));
    final result = m['result'];
    final answer = read && result is Map<String, Object?>
        ? _type(
            result['schema'],
            'result $method',
            const [],
            '${declaration.prefix}${_upper(name)}Answer',
            input: false,
          )
        : null;
    final type = answer == null
        ? 'void'
        : '${answer.type}${answer.nullable ? '?' : ''}';
    final signature = [
      for (final p in params)
        '${p.required && !p.type.nullable ? 'required ' : ''}'
            '${p.type.type}${p.required && !p.type.nullable || p.type.type == 'Object?' ? '' : '?'}'
            ' ${p.dart}',
    ];
    out.write(
      _wrapped(
        '  Future<$type> $name(',
        signature,
        open: '{',
        close: '}',
        tail: ') =>\n',
      ),
    );
    final sent = [
      for (final p in params)
        _sent(p.key, p.dart, p.type, optional: !p.required || p.type.nullable),
    ];
    final head = answer == null
        ? '      rpc.call(${declaration.prefix}Methods.$name, '
        : '      rpc.read(${declaration.prefix}Methods.$name, ';
    out.write(
      _wrapped(
        head,
        sent,
        open: sent.isEmpty ? 'const {' : '{',
        close: '}',
        tail: answer == null ? ');\n' : ', ${_reader(answer)});\n',
      ),
    );
    return out.toString();
  }

  String _reader(_Type t) => t.nullable && t.type != 'Object?'
      ? '(json) => json == null ? null : ${t.read}(json)'
      : t.read;

  /// The entry of the params or of a sent object for the value [dart].
  String _sent(String key, String dart, _Type t, {required bool optional}) {
    final write = t.write;
    if (!optional) return '${dartString(key)}: ${write?.call(dart) ?? dart}';
    if (write == null) return '${dartString(key)}: ?$dart';
    return 'if ($dart case final v?) ${dartString(key)}: ${write('v')}';
  }

  /// [head][open][items][close][tail] on one line, or an item per line.
  String _wrapped(
    String head,
    List<String> items, {
    required String open,
    required String close,
    required String tail,
  }) {
    if (items.isEmpty && open == '{') return '$head$tail';
    if (items.isEmpty) return '$head$open$close$tail';
    final line = '$head$open${items.join(', ')}$close$tail';
    if (line.trimRight().length <= dartWidth) return line;
    final indent = ' ' * (head.length - head.trimLeft().length);
    return '$head$open\n${items.map((i) => '$indent  $i,\n').join()}'
        '$indent$close$tail';
  }

  String _class(_Model m, {required bool input}) {
    final out = StringBuffer();
    if (m.description case final d?) out.write(dartDoc('', d));
    String optional(_Type t, bool required) =>
        t.type == 'Object?' || (required && !t.nullable) ? '' : '?';
    out
      ..writeln('class ${m.name} {')
      ..write(
        _wrapped(
          '  const ${m.name}(',
          [
            for (final f in m.fields)
              '${!input || (f.required && !f.type.nullable) ? 'required ' : ''}this.${f.dart}',
          ],
          open: '{',
          close: '}',
          tail: ');\n',
        ),
      )
      ..writeln();
    if (!input) {
      out
        ..writeln('  factory ${m.name}.fromJson(JsonMap json) {')
        ..writeln('    final r = AnswerFields(json);')
        ..writeln('    return ${m.name}(');
      for (final f in m.fields) {
        final how = !f.required
            ? 'optional'
            : f.type.nullable
            ? 'nullable'
            : 'required';
        out.writeln(
          '      ${f.dart}: r.$how(${dartString(f.key)}, ${f.type.read}),',
        );
      }
      out
        ..writeln('    );')
        ..writeln('  }')
        ..writeln();
    }
    for (final f in m.fields) {
      if (f.doc case final d?) out.write(dartDoc('  ', d));
      out.writeln(
        '  final ${f.type.type}${optional(f.type, f.required)} ${f.dart};',
      );
    }
    if (input) {
      out
        ..writeln()
        ..writeln('  JsonMap toJson() => {');
      for (final f in m.fields) {
        out.writeln(
          '    ${_sent(f.key, f.dart, f.type, optional: !f.required || f.type.nullable)},',
        );
      }
      out.writeln('  };');
    }
    out.writeln('}');
    return out.toString();
  }

  /// The type of [schema] at the place [root] [path] (the grammar of
  /// `InlineEnum`); an object without a name of its own becomes [name].
  _Type _type(
    Object? schema,
    String root,
    List<String> path,
    String name, {
    required bool input,
  }) {
    final place = path.isEmpty ? root : '$root ${path.join('.')}';
    _Type nullable(_Type t) =>
        (type: t.type, nullable: true, read: t.read, write: t.write);
    _Type plain(String type, String read, [String Function(String v)? write]) =>
        (type: type, nullable: false, read: read, write: write);
    _Type nothing() {
      untyped.add(place);
      return (
        type: 'Object?',
        nullable: false,
        read: 'readUntyped',
        write: null,
      );
    }

    _Type enumOf(String dart) =>
        plain(dart, 'readCode($dart.values)', (v) => '$v.wire');

    if (schema is! Map<String, Object?>) return nothing();

    if (schema[r'$ref'] case final String ref) {
      final target = ref.substring(ref.lastIndexOf('/') + 1);
      final s = schemas[target];
      if (s is! Map<String, Object?>) {
        throw FormatException('$place: no schema «$target»');
      }
      if (_sharedPart.hasMatch(target) && !target.startsWith('doc:')) {
        return _type(s, root, path, name, input: input);
      }
      if (coreModels[target] case final model? when !input) {
        return plain(model, 'readObject($model.fromJson)');
      }
      if (closedList(s) != null) return enumOf(renamed[target]?.dart ?? target);
      return _type(s, target, const [], _upper(_name(target)), input: input);
    }

    // `null` as one of the values: the rest of the schema.
    for (final key in const ['anyOf', 'oneOf']) {
      final branches = schema[key];
      if (branches is! List<Object?>) continue;
      final rest = [
        for (final b in branches)
          if (!(b is Map<String, Object?> && b['type'] == 'null')) b,
      ];
      if (rest.length == 1 && branches.length == 2) {
        return nullable(_type(rest.single, root, path, name, input: input));
      }
    }
    if (schema['allOf'] case [final only]) {
      return _type(only, root, path, name, input: input);
    }
    if (schema['type'] case final List<Object?> types) {
      final rest = [
        for (final t in types)
          if (t != 'null') t,
      ];
      if (rest.length != 1) return nothing();
      final t = _type(
        {...schema, 'type': rest.single},
        root,
        path,
        name,
        input: input,
      );
      return rest.length < types.length ? nullable(t) : t;
    }

    if (closedList(schema) != null) {
      // Only the lists `server_enums.g.dart` has are enums here.
      final dart = inline[place];
      final values = schema['enum'];
      final t = dart != null ? enumOf(dart) : plain('String', 'readString');
      return values is List<Object?> && values.contains(null) ? nullable(t) : t;
    }
    if (schema['enum'] case final List<Object?> values
        when values.every((v) => v is int)) {
      return plain('int', 'readInt');
    }

    switch (schema['type']) {
      case 'string':
        final pattern = schema['pattern'];
        if (pattern is String && _decimal.hasMatch(pattern)) {
          return plain('Decimal', 'readDecimal', (v) => '$v.toString()');
        }
        if (pattern == _month) {
          return plain('Period', 'readPeriod', (v) => '$v.toString()');
        }
        return switch (schema['format']) {
          'date' => plain('CalendarDate', 'readDate', (v) => '$v.toString()'),
          'date-time' => plain(
            'DateTime',
            'readMoment',
            (v) => '$v.toUtc().toIso8601String()',
          ),
          _ => plain('String', 'readString'),
        };
      case 'integer':
        return plain('int', 'readInt');
      case 'boolean':
        return plain('bool', 'readBool');
      case 'number':
        throw FormatException(
          '$place: a JSON number with a fraction — the server gives a decimal '
          'as a string (kernel::Amount, Decimal)',
        );
      case 'array':
        final item = _type(
          schema['items'],
          root,
          path.isEmpty
              ? const ['[]']
              : [...path.take(path.length - 1), '${path.last}[]'],
          name,
          input: input,
        );
        final one = '${item.type}${item.nullable ? '?' : ''}';
        final write = item.write;
        return plain(
          'List<$one>',
          'readList(${_reader(item)})',
          write == null
              ? null
              : (v) => item.nullable
                    ? '[for (final e in $v) e == null ? null : ${write('e')}]'
                    : '[for (final e in $v) ${write('e')}]',
        );
      case 'object':
        return _object(schema, root, path, name, input: input) ??
            (schema['additionalProperties'] == true ||
                    schema.keys.any((k) => k.startsWith('x-'))
                ? plain('JsonMap', 'readJsonMap')
                : nothing());
      default:
        return nothing();
    }
  }

  /// The class of an object with fields, the map of an object whose keys are
  /// data; `null` for an object that says neither.
  _Type? _object(
    Map<String, Object?> schema,
    String root,
    List<String> path,
    String name, {
    required bool input,
  }) {
    final place = path.isEmpty ? root : '$root ${path.join('.')}';
    final more = schema['additionalProperties'];
    final properties = schema['properties'];
    if (properties is! Map<String, Object?> || properties.isEmpty) {
      if (more is! Map<String, Object?> || more.isEmpty) return null;
      final v = _type(more, root, [...path, '*'], name, input: input);
      final write = v.write;
      return (
        type: 'Map<String, ${v.type}${v.nullable ? '?' : ''}>',
        nullable: false,
        read: 'readMap(${_reader(v)})',
        write: write == null
            ? null
            : (m) => '{for (final e in $m.entries) e.key: ${write('e.value')}}',
      );
    }
    // The title of the result of a method is the name of its type.
    final title = schema['title'];
    final named =
        root.startsWith('result ') &&
            path.isEmpty &&
            title is String &&
            RegExp(r'^[A-Z]\w*$').hasMatch(title)
        ? title
        : name;
    if (more is Map<String, Object?> && more.isNotEmpty) {
      untyped.add('$place *');
    }
    final before = made[named];
    if (before == null) {
      if (schemas[named] case final Map<String, Object?> s
          when closedList(s) != null) {
        throw FormatException(
          '$place: «$named» is a closed list of the server too — give the '
          'answer a name of its own (#[schemars(rename = …)])',
        );
      }
      made[named] = _shape(schema);
      final required = {
        for (final r in schema['required'] as List<Object?>? ?? const []) r,
      };
      final fields = [
        for (final MapEntry(:key, :value) in properties.entries)
          (
            key: key,
            dart: _name(key),
            required: required.contains(key),
            doc: value is Map<String, Object?>
                ? _text(value['description'])
                : null,
            type: _type(
              value,
              root,
              [...path, key],
              '$named${_upper(_name(key))}',
              input: input,
            ),
          ),
      ];
      (input ? inputs : models).add((
        name: named,
        description: _text(schema['description']),
        fields: fields,
      ));
    } else if (before != _shape(schema)) {
      throw FormatException('$place: two schemas give the class «$named»');
    }
    return (
      type: named,
      nullable: false,
      read: 'readObject($named.fromJson)',
      write: input ? (v) => '$v.toJson()' : null,
    );
  }

  /// The fields of an object, to tell a second use of a name from a clash.
  static String _shape(Map<String, Object?> schema) =>
      (schema['properties']! as Map<String, Object?>).keys.join(',');
}
