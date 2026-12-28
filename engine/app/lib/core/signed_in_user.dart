import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'json.dart';

/// The user of a session (`session.user`).
class SessionUser {
  const SessionUser({
    required this.id,
    required this.name,
    this.hasPassword = false,
    this.position = '',
  });

  factory SessionUser.fromJson(JsonMap json) {
    final r = JsonReader(json);
    return SessionUser(
      id: r.stringOr('id', ''),
      name: r.stringOr('name', ''),
      hasPassword: r.boolOr('hasPassword', false),
      position: r.stringOr('position', ''),
    );
  }

  final String id;
  final String name;
  final bool hasPassword;
  final String position;
}

/// The signed-in user (`null` without users or before the login). The login is
/// `features/auth`, which the core cannot import: `startOverrides`
/// (`bootstrap.dart`) gives the user of its session here, as it plugs in the
/// other features. A widget shown on its own (in some tests) has no user.
final currentUserProvider = Provider<SessionUser?>((ref) => null);
