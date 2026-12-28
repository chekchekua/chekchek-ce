import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/ui/ds/ds.dart';
import '../../core/ui/error_view/error_view.dart';
import '../users/access_api.dart';
import '../users/check_list/check_list.dart';

/// The role a new service gets unless the administrator chooses another one:
/// «Лише перегляд».
const defaultServiceRole = 'viewer';

/// The name of the choice of roles in the forms and in the refusals of the
/// server.
const serviceRolesField = 'roles';

/// What a service may do in the database: the roles of the database as boxes,
/// with what each chosen one allows in words, and what no service may do.
class ServiceRolesField extends ConsumerWidget {
  const ServiceRolesField({
    super.key,
    required this.selected,
    required this.onChanged,
    this.errorText,
    this.autofocus = false,
  });

  final List<String> selected;

  /// `null` while the form is saved.
  final ValueChanged<List<String>>? onChanged;
  final String? errorText;
  final bool autofocus;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final roles = ref.watch(rolesListProvider(false));
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text('Права', style: DsText.strong(context)),
        Text(
          'Що сервіс може з даними бази. Хоч би які права він мав, '
          'користувачів, ключів доступу й баз він не змінює.',
          style: DsText.captionMuted(context),
        ),
        const SizedBox(height: DsSpace.xs),
        if (roles.value case final list?) ...[
          CheckList(
            name: serviceRolesField,
            items: [
              for (final r in list)
                CheckListItem(r.code, r.name, hint: r.description),
            ],
            selected: selected.toSet(),
            itemWidth: 250,
            errorText: errorText,
            autofocus: autofocus,
            onChanged: onChanged,
          ),
          for (final r in list)
            if (selected.contains(r.code) && r.description.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: DsSpace.xs),
                child: Text(
                  '${r.name}: ${r.description}',
                  key: Key('service-role-${r.code}'),
                  style: DsText.caption(context),
                ),
              ),
        ] else ...[
          if (roles.error case final error?)
            ErrorPanel(
              key: const Key('service-roles-error'),
              error: error,
              compact: true,
              onRetry: () => ref.invalidate(rolesListProvider(false)),
            )
          else
            const BusyBar(busy: true),
          if (errorText != null)
            CheckList(
              name: serviceRolesField,
              items: const [],
              selected: const {},
              errorText: errorText,
            ),
        ],
      ],
    );
  }
}
