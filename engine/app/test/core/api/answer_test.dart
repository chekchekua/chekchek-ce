import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/api/answer.dart';
import 'package:oblik/core/models/server_enums.g.dart';

import '../../support/fake_rpc.dart';

void main() {
  Matcher fails(String message) => throwsA(
    isA<AnswerException>().having((e) => e.message, 'message', message),
  );

  test('a required field that is not there is an error, not a default', () {
    const r = AnswerFields({'reason': null});
    expect(
      () => r.required('code', readString),
      fails('code: сервер не дав обов\'язкового поля'),
    );
    expect(
      () => r.required('reason', readString),
      fails('reason: очікувалося рядок, отримано «null»'),
    );
  });

  test(
    'null is a value of a nullable field; an optional one may be absent',
    () {
      const r = AnswerFields({'reason': null});
      expect(r.nullable('reason', readString), isNull);
      expect(
        () => r.nullable('note', readString),
        fails('note: сервер не дав обов\'язкового поля'),
      );
      expect(r.optional('note', readString), isNull);
    },
  );

  test('a sum is a decimal in a string, never a JSON number', () {
    expect('${readDecimal('1200.50')}', '1200.50');
    expect(() => readDecimal(1200.5), throwsA(isA<AnswerException>()));
  });

  test('an unknown code of a closed list is an error', () {
    final read = readCode(OrgKind.values);
    expect(read(OrgKind.values.first.wire), OrgKind.values.first);
    expect(() => read('NEW_CODE'), throwsA(isA<AnswerException>()));
  });

  test('a mismatch names the method and the path of the field', () async {
    final rpc = FakeRpc()
      ..onValue('x.get', {
        'forms': [
          {
            'sums': {'begin': '1.00'},
          },
          {
            'sums': {'begin': 'багато'},
          },
        ],
      });
    await expectLater(
      rpc.read(
        'x.get',
        const {},
        readObject(
          (j) => AnswerFields(j).required(
            'forms',
            readList(
              readObject(
                (f) => AnswerFields(f).required('sums', readMap(readDecimal)),
              ),
            ),
          ),
        ),
      ),
      fails('x.get: forms[1].sums.begin: Некоректне число: «багато»'),
    );
  });
}
