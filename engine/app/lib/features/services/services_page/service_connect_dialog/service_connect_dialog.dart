import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../../../core/diagnostics/client_diagnostics.dart';
import '../../../../core/models/meta.dart';
import '../../../../core/providers.dart';
import '../../../../core/rpc/rpc_exception.dart';
import '../../../../core/ui/ds/ds.dart';
import '../../../../core/ui/error_view/error_view.dart';
import '../../../../core/ui/form_dialog/form_dialog.dart';
import '../../../../core/validation/validation_errors.dart';
import '../../../users/agent_setup_api.dart';
import '../../service_code.dart';
import '../../service_roles_field.dart';
import '../../service_secrets_view.dart';
import '../../services_api.dart';

/// The address of a service, typed when it is connected and in its card.
const serviceUrlField = FieldMeta(
  name: 'url',
  label: 'Адреса для повідомлень',
  kind: FieldKind.string,
  hint: 'https://crm.example.ua/chekchek',
);

/// The name of a service.
const serviceNameField = FieldMeta(
  name: 'name',
  label: 'Назва',
  kind: FieldKind.string,
  required: true,
  hint: 'Як у журналі змін: «Наша CRM»',
);

/// What is wrong with an address before the server sees it: only `https` is
/// taken, and a service that is already registered must not lose its address
/// to a slip of the pen.
List<FieldMessage> checkServiceUrl(Map<String, Object?> values) {
  final url = (values[serviceUrlField.name]?.toString() ?? '').trim();
  return [
    if (url.isNotEmpty && Uri.tryParse(url)?.scheme != 'https')
      FieldMessage(
        field: serviceUrlField.name,
        message: 'Адреса має починатися з https://',
      ),
  ];
}

/// A service just connected: its key and, with an address, its secret, both
/// shown once. [refusal] tells why the address was not taken: the service is
/// connected all the same.
class ConnectedService {
  const ConnectedService({
    required this.code,
    required this.name,
    required this.key,
    this.secret,
    this.refusal,
    this.programUrl,
  });

  final String code;
  final String name;
  final String key;
  final String? secret;
  final Object? refusal;

  /// Where the service calls the program; `null` when the server did not tell.
  final String? programUrl;
}

/// «Під'єднати сервіс»: its name, its code (suggested from the name until it is
/// typed), its address and its rights («Лише перегляд» unless others are
/// chosen). `ext.service.create`, then `webhook.set` for the address; the step
/// after the save shows the key and the secret once. Pops the
/// [ConnectedService].
class ServiceConnectDialog extends ConsumerStatefulWidget {
  const ServiceConnectDialog({super.key, this.taken = const []});

  /// The codes of the services there are.
  final List<String> taken;

  @override
  ConsumerState<ServiceConnectDialog> createState() =>
      _ServiceConnectDialogState();
}

class _ServiceConnectDialogState extends ConsumerState<ServiceConnectDialog> {
  static const _code = FieldMeta(
    name: 'code',
    label: 'Код',
    kind: FieldKind.string,
    required: true,
    hint: 'Малі латинські літери, цифри й «_»: crm',
  );

  List<String> _roles = const [defaultServiceRole];
  late final ClientDiagnostics _diagnostics;

  @override
  void initState() {
    super.initState();
    _diagnostics = ref.read(clientDiagnosticsProvider);
  }

  @override
  void dispose() {
    _diagnostics.hideSecret(this);
    super.dispose();
  }

  Future<ConnectedService> _save(Map<String, Object?> values) async {
    String text(FieldMeta f) => (values[f.name]?.toString() ?? '').trim();
    final api = ref.read(servicesApiProvider);
    final setup = ref.read(agentSetupApiProvider);
    final (code, name) = (text(_code), text(serviceNameField));
    final url = text(serviceUrlField);

    final key = await api.create(code: code, name: name, roles: _roles);
    // From here on the service exists and its key is shown whatever happens.
    String? secret;
    Object? refusal;
    if (url.isNotEmpty) {
      try {
        secret = await api.address(code, url: url);
      } on Object catch (e) {
        refusal = e;
      }
    }
    String? programUrl;
    try {
      programUrl = (await setup.setup()).rpcUrl;
    } on Object catch (_) {
      // Its programmer finds the address in the help.
    }
    return ConnectedService(
      code: code,
      name: name,
      key: key,
      secret: secret,
      refusal: refusal,
      programUrl: programUrl == null || programUrl.isEmpty ? null : programUrl,
    );
  }

  List<FieldMessage> _check(Map<String, Object?> values) => [
    ...checkServiceUrl(values),
    if (_roles.isEmpty)
      const FieldMessage(
        field: serviceRolesField,
        message:
            'Виберіть права сервісу: без жодної ролі він нічого не прочитає',
      ),
  ];

  /// The code follows the name until the administrator types his own.
  void _suggest(
    String field,
    Map<String, Object?> before,
    Map<String, Object?> values,
    void Function(String field, Object? value) set,
  ) {
    if (field != serviceNameField.name) return;
    String suggested(Map<String, Object?> from) => suggestServiceCode(
      '${from[serviceNameField.name] ?? ''}',
      widget.taken,
    );
    final code = '${before[_code.name] ?? ''}'.trim();
    if (code.isNotEmpty && code != suggested(before)) return;
    set(_code.name, suggested(values));
  }

  @override
  Widget build(BuildContext context) => FormDialog<ConnectedService>(
    id: 'service-connect',
    title: 'Під\'єднати сервіс',
    message:
        'Код потрібен програмістові сервісу, потім його не змінити. На адресу '
        'програма одразу надсилає нові документи й зміни; без адреси сервіс '
        'питає про них сам.',
    fields: const [serviceNameField, _code, serviceUrlField],
    saveLabel: 'Під\'єднати',
    saveIcon: Icons.add_link,
    onEdited: _suggest,
    check: _check,
    outside: const {serviceRolesField},
    changed: () => !listEquals(_roles, const [defaultServiceRole]),
    save: _save,
    below: (context, scope) => Padding(
      padding: const EdgeInsets.only(top: DsSpace.lg),
      child: ServiceRolesField(
        selected: _roles,
        errorText: scope.fieldMessages[serviceRolesField],
        onChanged: scope.busy
            ? null
            : (roles) {
                scope.edited(serviceRolesField);
                setState(() => _roles = roles);
              },
      ),
    ),
    result: FormDialogResult(
      title: (done) => 'Сервіс «${done.name}» під\'єднано',
      focusDone: false,
      onShown: (_) => _diagnostics.showSecret(this),
      build: _shown,
    ),
  );

  Widget _shown(BuildContext context, ConnectedService done) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      if (done.refusal case final refusal?) ...[
        NoticeBanner(
          key: const Key('service-address-refused'),
          tone: StatusTone.error,
          text:
              'Сервіс під\'єднано, але адресу для повідомлень не прийнято. '
              'Задайте її в картці сервісу.',
          details: _reasons(refusal),
        ),
        const SizedBox(height: DsSpace.lg),
      ],
      ServiceSecretsView(
        items: [
          ServiceSecret.key(done.key),
          if (done.secret case final secret?) ServiceSecret.secret(secret),
          if (done.programUrl case final url?) ServiceSecret.programUrl(url),
        ],
      ),
    ],
  );

  static List<String> _reasons(Object refusal) {
    final fields = ValidationErrors.of(refusal);
    return fields.isEmpty
        ? [describeError(refusal)]
        : [for (final m in fields.all) m.message];
  }
}
