/// Reading an answer of the server by the description of the API: what the
/// generated models (`tool/server_api.dart`) are read with.
///
/// Unlike [JsonReader], nothing here guesses: a field that the description
/// calls required must be there, a value must have the type of the description,
/// and what the server may leave out is `null` in the client, never a default.
/// A mismatch is an [AnswerException] that names the method and the path of the
/// field, so an inexact description is an error at once and not an empty cell.
library;

import '../format/calendar_date.dart';
import '../format/decimal.dart';
import '../format/period.dart';
import '../json.dart';
import '../rpc/rpc_client.dart';
import '../wire_enum.dart';

/// Reads one JSON value as a [T], or throws an [AnswerException].
typedef Read<T> = T Function(Object? json);

/// An answer that does not match the description of the API.
class AnswerException extends FormatException {
  const AnswerException(this.path, this.reason);

  AnswerException._expected(String what, Object? got)
    : this('', 'очікувалося $what, отримано ${_shown(got)}');

  /// Where in the answer: `statements.package.get: forms[0].title`.
  final String path;
  final String reason;

  @override
  String get message => path.isEmpty ? reason : '$path: $reason';

  AnswerException _under(String step) => AnswerException(
    path.isEmpty
        ? step
        : path.startsWith('[')
        ? '$step$path'
        : '$step.$path',
    reason,
  );

  static String _shown(Object? got) {
    final text = '$got';
    return text.length <= 60 ? '«$text»' : '«${text.substring(0, 60)}…»';
  }
}

T _at<T>(String step, Read<T> read, Object? json) {
  try {
    return read(json);
  } on AnswerException catch (e) {
    throw e._under(step);
  } on FormatException catch (e) {
    throw AnswerException(step, e.message);
  }
}

/// The fields of an object of an answer.
extension type const AnswerFields(JsonMap map) {
  /// A field that every answer has, with a value.
  T required<T>(String key, Read<T> read) => _at(key, read, _present(key));

  /// A field that every answer has; `null` is a value of it.
  T? nullable<T>(String key, Read<T> read) =>
      _present(key) == null ? null : _at(key, read, map[key]);

  /// A field that an answer may leave out.
  T? optional<T>(String key, Read<T> read) =>
      map[key] == null ? null : _at(key, read, map[key]);

  Object? _present(String key) => map.containsKey(key)
      ? map[key]
      : throw AnswerException(key, 'сервер не дав обов\'язкового поля');
}

/// Reads a value of one JSON type.
Read<T> _of<T extends Object>(String what) =>
    (json) => json is T ? json : throw AnswerException._expected(what, json);

final Read<String> readString = _of('рядок');
final Read<int> readInt = _of('ціле число');
final Read<bool> readBool = _of('так або ні');
final Read<JsonMap> readJsonMap = _of('об\'єкт');

/// A value that the server does not describe.
Object? readUntyped(Object? json) => json;

/// A sum, a quantity, a rate: a decimal in a string, never a JSON number.
Decimal readDecimal(Object? json) => Decimal.parse(readString(json));
CalendarDate readDate(Object? json) => CalendarDate.parse(readString(json));
Period readPeriod(Object? json) => Period.parse(readString(json));

/// A moment (UTC).
DateTime readMoment(Object? json) => DateTime.parse(readString(json));

/// A value of a closed list of the server. A code that this client does not
/// know (a newer server) is an error: no value of the list may stand for it.
Read<E> readCode<E extends ServerEnum>(List<E> values) =>
    (json) =>
        parseWire(values, json) ??
        (throw AnswerException._expected('значення з переліку', json));

/// An object by the `fromJson` of its model.
Read<T> readObject<T>(T Function(JsonMap json) model) =>
    (json) => model(readJsonMap(json));

Read<List<T>> readList<T>(Read<T> item) => (json) {
  final list = _of<List<Object?>>('список')(json);
  return [for (final (i, v) in list.indexed) _at('[$i]', item, v)];
};

/// An object whose keys are data (the columns of a form, the kinds of a count).
Read<Map<String, T>> readMap<T>(Read<T> value) =>
    (json) => {
      for (final MapEntry(key: k, value: v) in readJsonMap(json).entries)
        k: _at(k, value, v),
    };

/// A typed call: the answer of a method as [T].
extension AnswerRpc on Rpc {
  Future<T> read<T>(String method, JsonMap params, Read<T> read) async {
    final json = await call(method, params);
    try {
      return read(json);
    } on AnswerException catch (e) {
      throw AnswerException('$method: ${e.path}', e.reason);
    }
  }
}
