// The rule that says one cause once (`repeatedNotices`): whom it is about is
// listed, a word-for-word repeat is counted, and what differs in the code or in
// the way out stays apart.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/models/repeated_notices.dart';

typedef _Notice = ({String? code, String text, String fix});

_Notice _notice(
  String text, {
  String? code = 'payroll.no_tin',
  String fix = '',
}) => (code: code, text: text, fix: fix);

List<RepeatedNotices<_Notice>> _group(List<_Notice> items) => repeatedNotices(
  items,
  text: (n) => n.text,
  code: (n) => n.code,
  rest: (n) => n.fix,
);

void main() {
  test('one cause of several people: the cause once and the people', () {
    final [cause] = _group([
      for (final p in ['Бойко', 'Коваль', 'Лис', 'Рак', 'Сом'])
        _notice('$p: не вказано РНОКПП'),
    ]);
    expect(cause.message, 'Не вказано РНОКПП');
    expect(cause.items, hasLength(5));
    expect(cause.folds, isTrue);
    expect(cause.subjectsLine(), 'Стосується 5: Бойко; Коваль; Лис і ще 2');
    expect(
      cause.subjectsLine(all: true),
      'Стосується 5: Бойко; Коваль; Лис; Рак; Сом',
    );
  });

  test('a word-for-word repeat is counted, one person is not taken apart', () {
    final [repeated, single] = _group([
      _notice('Не вказано одиницю', code: 'trade.unit_missing'),
      _notice('Бойко: не вказано РНОКПП'),
      _notice('Не вказано одиницю', code: 'trade.unit_missing'),
    ]);
    expect(repeated.message, 'Не вказано одиницю (×2)');
    expect(repeated.subjectsLine(), isNull);
    expect(single.message, 'Бойко: не вказано РНОКПП');
  });

  test('another code, another way out or no code at all — another cause', () {
    final causes = _group([
      _notice('Бойко: не вказано РНОКПП'),
      _notice('Лис: не вказано РНОКПП', code: 'hr.no_tin'),
      _notice('Рак: не вказано РНОКПП', fix: 'Відкрийте картку'),
      _notice('Сом: не вказано РНОКПП', code: null),
      _notice('Кит: не вказано РНОКПП', code: null),
    ]);
    expect(causes, hasLength(5));
  });
}
