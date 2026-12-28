import 'package:flutter/foundation.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../../../core/ui/ds/ds.dart';
import '../../../../core/ui/form_dialog/form_dialog.dart';
import '../../../users/access_api.dart';
import '../../service_roles_field.dart';
import '../../services_api.dart';

/// «Змінити права…» of a service (`access.userRoles.set`): the roles of the
/// database as boxes. Pops the saved roles.
class ServiceRolesDialog extends ConsumerStatefulWidget {
  const ServiceRolesDialog({super.key, required this.service});

  final ServiceInfo service;

  @override
  ConsumerState<ServiceRolesDialog> createState() => _ServiceRolesDialogState();
}

class _ServiceRolesDialogState extends ConsumerState<ServiceRolesDialog> {
  late final List<String> _saved = [
    for (final r in widget.service.roles) r.code,
  ];
  late List<String> _roles = _saved;

  Future<List<String>> _save(Map<String, Object?> _) async {
    await ref
        .read(accessApiProvider)
        .setUserRoles(widget.service.user.id, _roles);
    return _roles;
  }

  @override
  Widget build(BuildContext context) => FormDialog<List<String>>(
    id: 'service-roles',
    title: 'Права сервісу «${widget.service.name}»',
    fields: const [],
    outside: const {serviceRolesField},
    changed: () => !setEquals(_roles.toSet(), _saved.toSet()),
    save: _save,
    header: Text(
      'Нові права діють одразу, ключ доступу той самий.',
      style: DsText.caption(context),
    ),
    below: (context, scope) => ServiceRolesField(
      selected: _roles,
      autofocus: true,
      errorText: scope.fieldMessages[serviceRolesField],
      onChanged: scope.busy
          ? null
          : (roles) {
              scope.edited(serviceRolesField);
              setState(() => _roles = roles);
            },
    ),
  );
}
