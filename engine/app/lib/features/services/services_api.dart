import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../core/json.dart';
import '../../core/models/server_enums.g.dart';
import '../../core/providers.dart';
import '../../core/reload_on_changes.dart';
import '../../core/rpc/rpc_client.dart';
import '../auth/auth_models.dart';

/// The live key of a service, without the key itself.
class ServiceKeyInfo {
  const ServiceKeyInfo({required this.hint, this.createdAt, this.lastUsedAt});

  factory ServiceKeyInfo.fromJson(JsonMap json) {
    final r = JsonReader(json);
    return ServiceKeyInfo(
      hint: r.stringOr('hint', ''),
      createdAt: r.optString('createdAt'),
      lastUsedAt: r.optString('lastUsedAt'),
    );
  }

  /// The last 4 characters.
  final String hint;
  final String? createdAt;
  final String? lastUsedAt;
}

/// How the events reach a service (`delivery` of `ext.service.list`).
class ServiceDelivery {
  const ServiceDelivery({
    required this.state,
    this.waiting,
    this.resync = false,
    this.lastConfirmedAt,
    this.nextAttemptAt,
    this.lastError,
  });

  factory ServiceDelivery.fromJson(JsonMap json) {
    final r = JsonReader(json);
    return ServiceDelivery(
      state: ServiceDeliveryState.parse(r.optString('state')),
      waiting: r.optInt('waiting'),
      resync: r.boolOr('resync', false),
      lastConfirmedAt: r.optString('lastConfirmedAt'),
      nextAttemptAt: r.optString('nextAttemptAt'),
      lastError: r.optString('lastError'),
    );
  }

  /// `null` for a state this client does not know.
  final ServiceDeliveryState? state;

  /// The events after the last confirmed one; `null` if there is no place to
  /// count from.
  final int? waiting;

  /// The service must read everything again.
  final bool resync;
  final String? lastConfirmedAt;
  final String? nextAttemptAt;
  final String? lastError;
}

/// A role of a service.
class ServiceRoleInfo {
  const ServiceRoleInfo(this.code, this.name);

  final String code;
  final String name;
}

/// A connected service as `ext.service.list` shows it.
class ServiceInfo {
  const ServiceInfo({
    required this.code,
    required this.user,
    required this.delivery,
    this.url,
    this.key,
    this.roles = const [],
    this.contract = '',
    this.createdAt,
  });

  factory ServiceInfo.fromJson(JsonMap json) {
    final r = JsonReader(json);
    final webhook = r.optMap('webhook');
    final key = r.optMap('key');
    return ServiceInfo(
      code: r.requireString('code'),
      user: UserInfo.fromJson(r.mapOr('user')),
      delivery: ServiceDelivery.fromJson(r.mapOr('delivery')),
      url: webhook == null ? null : JsonReader(webhook).optString('url'),
      key: key == null ? null : ServiceKeyInfo.fromJson(key),
      roles: [
        for (final role in r.mapList('roles').map(JsonReader.new))
          ServiceRoleInfo(role.stringOr('code', ''), role.stringOr('name', '')),
      ],
      contract: r.stringOr('contract', ''),
      createdAt: r.optString('createdAt'),
    );
  }

  final String code;

  /// The user of the service: its name is the name of the service, and a
  /// disabled user is a service that is off.
  final UserInfo user;
  final ServiceDelivery delivery;

  /// Where the program sends the events; `null` when the service reads them
  /// itself.
  final String? url;
  final ServiceKeyInfo? key;
  final List<ServiceRoleInfo> roles;

  /// The version of the module contract the service was written for.
  final String contract;
  final String? createdAt;

  String get name => user.name;
  bool get disabled => user.disabled;
  String get rolesText => roles.map((r) => r.name).join(', ');
}

/// `ext.service.list`.
class ConnectedServices {
  const ConnectedServices({required this.items, required this.keepDays});

  final List<ServiceInfo> items;

  /// How many days the events wait for a service.
  final int keepDays;

  ServiceInfo? byCode(String code) =>
      items.where((s) => s.code == code).firstOrNull;
}

/// How a trial message ended.
typedef ServiceCheck = ({bool accepted, String message});

/// The methods of «Під'єднані сервіси»: `ext.service.*`, `ext.serviceToken.*`
/// and `webhook.*`. All of them are for a person with «Користувачі й ролі».
class ServicesApi {
  const ServicesApi(this.rpc);

  final Rpc rpc;

  Future<JsonReader> _call(String method, [JsonMap params = const {}]) async =>
      JsonReader(asJsonMap(await rpc.call(method, params), method));

  Future<ConnectedServices> list() async {
    final r = await _call('ext.service.list');
    return ConnectedServices(
      items: [for (final s in r.mapList('items')) ServiceInfo.fromJson(s)],
      keepDays: r.intOr('keepDays', 0),
    );
  }

  /// `ext.service.create`: the key of the new service.
  Future<String> create({
    required String code,
    required String name,
    required List<String> roles,
  }) async => (await _call('ext.service.create', {
    'code': code,
    'name': name,
    'roles': roles,
  })).requireString('token');

  /// `ext.serviceToken.create`: another key; the one before it stops working.
  Future<String> newKey(String service) async => (await _call(
    'ext.serviceToken.create',
    {'service': service},
  )).requireString('token');

  /// `webhook.set`: the address, or none without [url]. Returns the secret
  /// when the server made one (the first address of a service).
  Future<String?> address(String service, {String? url}) async => (await _call(
    'webhook.set',
    {'service': service, 'url': ?url},
  )).optString('secret');

  /// `webhook.secret.create`: another secret for the same address.
  Future<String> newSecret(String service) async => (await _call(
    'webhook.secret.create',
    {'service': service},
  )).requireString('secret');

  /// `webhook.check`: a trial message and how the service answered it.
  Future<ServiceCheck> check(String service) async {
    final r = await _call('webhook.check', {'service': service});
    return (
      accepted: r.boolOr('accepted', false),
      message: r.stringOr('message', ''),
    );
  }

  /// `webhook.delivery.run`: the attempts begin again at once.
  Future<void> deliverAgain(String service) =>
      _call('webhook.delivery.run', {'service': service});
}

final servicesApiProvider = Provider<ServicesApi>(
  (ref) => ServicesApi(ref.watch(rpcProvider)),
);

/// The connected services, read again when one of them or its user changes.
/// The state of the delivery is not in the feed: [servicesRefreshProvider].
final connectedServicesProvider = FutureProvider.autoDispose<ConnectedServices>(
  (ref) {
    reloadOnChanges(
      ref,
      (c) =>
          c.kind == AuditEntity.service ||
          c.kind == AuditEntity.user ||
          c.entity == '*',
    );
    return ref.watch(servicesApiProvider).list();
  },
);

/// While a page of the services is shown, reads [connectedServicesProvider]
/// again at the pace of the change poller: the attempts of the delivery write
/// nothing to the feed.
final servicesRefreshProvider = Provider.autoDispose<void>(
  (ref) =>
      repeatAtPollPace(ref, () => ref.invalidate(connectedServicesProvider)),
);
