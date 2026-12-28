// The typed client of a module is generated, not written: the calls and the
// models named in its `server_api.yaml` (tool/server_api.dart) are those of the
// current document of the API, byte for byte.
import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

import '../../tool/server_api/generate.dart';
import '../../tool/server_enums/generate.dart' show discoverPath, inlineEnums;
import 'workspace_sources.dart';

void main() {
  final document = File(discoverPath).readAsStringSync();

  for (final package in workspacePackages()) {
    final declared = File('$package/$declarationName');
    if (!declared.existsSync()) continue;
    test('$package: the generated client is the current API', () {
      final declaration = parseDeclaration(declared.readAsStringSync());
      expect(
        File('$package/${declaration.out}').readAsStringSync(),
        generateServerApi(
          jsonDecode(document) as Map<String, Object?>,
          declaration,
        ).text,
        reason: 'cd engine/app && dart run tool/server_api.dart',
      );
    });
  }

  group('the generator', () {
    Map<String, Object?> docOf(
      Map<String, Object?> result, {
      List<Object?> params = const [],
      Map<String, Object?> schemas = const {},
    }) => {
      'methods': [
        {
          'name': 'demo.thing.get',
          'params': params,
          'result': {'schema': result},
        },
      ],
      'components': {'schemas': schemas},
    };
    const declaration = (
      out: 'x.g.dart',
      prefix: 'Demo',
      methods: {'demo.thing.get': true},
    );
    String text(Map<String, Object?> doc) =>
        generateServerApi(doc, declaration).text;
    Map<String, Object?> object(
      Map<String, Object?> properties, [
      List<String> required = const [],
    ]) => {
      'title': 'DemoThing',
      'type': 'object',
      'properties': properties,
      'required': required,
    };

    test('decimals, dates and optional fields keep their meaning', () {
      final got = text(
        docOf(
          object(
            {
              'sum': {r'$ref': '#/components/schemas/Amount'},
              'rate': {
                'type': ['string', 'null'],
                'pattern': r'^-?\d+(\.\d+)?$',
              },
              'on': {'type': 'string', 'format': 'date'},
              'note': {'type': 'string'},
            },
            ['sum', 'rate', 'on'],
          ),
          schemas: {
            'Amount': {
              'type': 'string',
              'pattern': r'^-?\d{1,14}(\.\d{1,2})?$',
            },
          },
        ),
      );
      expect(got, contains("sum: r.required('sum', readDecimal),"));
      expect(got, contains("rate: r.nullable('rate', readDecimal),"));
      expect(got, contains("note: r.optional('note', readString),"));
      expect(got, contains('  final Decimal sum;\n'));
      expect(got, contains('  final Decimal? rate;\n'));
      expect(got, contains('  final CalendarDate on;\n'));
      expect(got, contains('  final String? note;\n'));
    });

    test('a JSON number with a fraction is refused', () {
      expect(
        () => text(
          docOf(
            object({
              'sum': {'type': 'number'},
            }),
          ),
        ),
        throwsFormatException,
      );
    });

    test('a field the server does not describe is told, not guessed', () {
      final got = generateServerApi(docOf(object({'data': true})), declaration);
      expect(got.text, contains('  final Object? data;\n'));
      expect(got.untyped, ['result demo.thing.get data']);
    });

    test('two different schemas do not share a class', () {
      Map<String, Object?> thing(String key) => {
        'type': 'object',
        'properties': {
          key: {'type': 'string'},
        },
      };
      expect(
        () => text(
          docOf(
            object({
              'a': {r'$ref': '#/components/schemas/DemoThing'},
            }),
            schemas: {'DemoThing': thing('b')},
          ),
        ),
        throwsFormatException,
      );
    });

    test('a list of objects in a parameter is a class with toJson', () {
      final got = text(
        docOf(
          {'type': 'boolean'},
          params: [
            {
              'name': 'lines',
              'required': true,
              'schema': {
                'type': 'array',
                'items': {
                  'type': 'object',
                  'properties': {
                    'sum': {'type': 'string', 'pattern': r'^-?\d+(\.\d+)?$'},
                  },
                },
              },
            },
          ],
        ),
      );
      expect(got, contains('Future<bool> thingGet({'));
      expect(got, contains('required List<DemoThingGetLines> lines'));
      expect(got, contains("if (sum case final v?) 'sum': v.toString(),"));
    });

    test('an inline list that the client names is its enum', () {
      final at = inlineEnums['OrgKind']!.also.firstWhere(
        (p) => p.startsWith('param '),
      );
      expect(at, 'param setup.profileDefault.get kind');
      final got = generateServerApi(
        {
          'methods': [
            {
              'name': 'setup.profileDefault.get',
              'params': [
                {
                  'name': 'kind',
                  'schema': {
                    'enum': ['LEGAL', 'FOP'],
                  },
                },
              ],
            },
          ],
          'components': {'schemas': <String, Object?>{}},
        },
        (
          out: 'x.g.dart',
          prefix: 'Setup',
          methods: {'setup.profileDefault.get': false},
        ),
      ).text;
      expect(got, contains('OrgKind? kind'));
    });

    test('a method that the document does not have fails', () {
      expect(
        () => generateServerApi(docOf(object(const {'a': true})), (
          out: '',
          prefix: 'Demo',
          methods: {'demo.gone': true},
        )),
        throwsFormatException,
      );
    });
  });
}
