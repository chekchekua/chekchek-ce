// The answers of the connected services for their tests: a CRM that gets the
// events, a site whose delivery stopped and a script that is off.
import 'package:oblik/core/json.dart';

import '../../support/fake_rpc.dart';
import '../../support/fixtures.dart';
import '../../support/fixtures_auth.dart';
import '../users/access_fixtures.dart';

const crmUserId = '0192f000-0000-7000-8000-0000000000c1';
const siteUserId = '0192f000-0000-7000-8000-0000000000c2';
const crmKey = 'local.agt_0123456789abcdef_crm';
const crmSecret = 'whsec_0123456789abcdef';

final viewerRole = roleSummaryJson(
  '0192f000-0000-7000-8000-00000000r009',
  'viewer',
  'Лише перегляд',
  system: true,
  description: 'Бачить усе, нічого не змінює',
);

JsonMap serviceJson(
  String code,
  String name, {
  String? userId,
  String? url,
  String state = 'SENDING',
  bool disabled = false,
  int? waiting = 0,
  bool resync = false,
  String? lastConfirmedAt,
  String? nextAttemptAt,
  String? lastError,
  JsonMap role = const {'code': 'viewer', 'name': 'Лише перегляд'},
}) => {
  'code': code,
  'user': userJson(
    userId ?? 'user-$code',
    name,
    kind: 'SERVICE',
    disabled: disabled,
    version: 3,
  ),
  'contract': '2.0',
  if (url != null) 'webhook': {'url': url},
  'createdAt': '2026-10-01T08:00:00Z',
  'key': {
    'hint': 'ab12',
    'createdAt': '2026-10-01T08:00:00Z',
    'lastUsedAt': '2026-10-30T08:00:00Z',
  },
  'roles': [role],
  'delivery': {
    'state': state,
    'waiting': ?waiting,
    'resync': resync,
    'lastConfirmedAt': ?lastConfirmedAt,
    'nextAttemptAt': ?nextAttemptAt,
    'lastError': ?lastError,
  },
};

const crmUrl = 'https://crm.example.ua/chekchek';

JsonMap crm({String state = 'SENDING', bool disabled = false}) => serviceJson(
  'crm',
  'Наша CRM',
  userId: crmUserId,
  url: crmUrl,
  state: disabled ? 'OFF' : state,
  disabled: disabled,
  lastConfirmedAt: '2026-10-30T08:00:00Z',
);

final stoppedSite = serviceJson(
  'site',
  'Сайт',
  userId: siteUserId,
  url: 'https://shop.example.ua/hook',
  state: 'STOPPED',
  waiting: 7,
  lastError: 'сервіс відповів 500',
);

/// A server with [services] and the roles of a Community database.
FakeRpc servicesRpc(List<JsonMap> services) =>
    withServices(standardRpc(), services);

/// [rpc] with the answers of [servicesRpc].
FakeRpc withServices(FakeRpc rpc, List<JsonMap> services) => withAccess(rpc)
  ..onValue('ui.prefs.get', const <String, Object?>{})
  ..on('ui.prefs.set', (_) => null)
  ..on('access.role.list', (_) => [adminRole, viewerRole])
  ..on(
    'access.userRoles.set',
    (p) => effectiveJson(p['user'].toString(), 'Наша CRM'),
  )
  ..on('ext.service.list', (_) => {'items': services, 'keepDays': 90})
  ..onValue('ext.list', {
    'items': [
      {
        'service': 'crm',
        'serviceName': 'Наша CRM',
        'active': true,
        'targetKind': 'DOCUMENT',
        'target': 'trade.sales_invoice',
        'version': 1,
        'fields': [
          {
            'code': 'stage',
            'label': 'Етап угоди',
            'kind': {'type': 'STRING'},
          },
        ],
        'actions': [
          {'code': 'close', 'label': 'Закрити угоду'},
        ],
      },
    ],
  })
  ..onValue('server.agentSetup.get', {
    'rpcUrl': 'http://127.0.0.1:17380/rpc',
    'channels': const <Object?>[],
    'local': true,
  });
