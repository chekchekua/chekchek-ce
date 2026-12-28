import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart' hide LoadingIndicator;

import '../../../../../core/format/formatters.dart';
import '../../../../../core/ui/actions/action_host/action_host.dart';
import '../../../../../core/ui/actions/app_commands.dart';
import '../../../../../core/ui/ds/ds.dart';
import '../../../../../core/routes.dart';
import '../../../../attachments/attachments_api.dart';
import '../panel_data.dart';
import '../panel_doc.dart';

/// Header of the bottom panel (32 px, visible also when it is collapsed):
/// one line of tabs, the totals of the entries and the panel buttons.
class PostingsHeader extends ConsumerWidget {
  const PostingsHeader({
    super.key,
    required this.doc,
    required this.tab,
    required this.onTab,
    required this.collapsed,
    required this.onToggleCollapsed,
  });

  final PanelDoc doc;

  /// The selected tab as stored ([effectivePanelTab] picks the shown one).
  final String? tab;
  final ValueChanged<String> onTab;
  final bool collapsed;
  final VoidCallback onToggleCollapsed;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final scheme = Theme.of(context).colorScheme;
    final m = movementsOf(ref, doc)?.value;
    final key = doc.key;
    final fileCount = doc.files && key != null
        ? ref.watch(attachmentListProvider(key.id)).value?.items.length
        : null;
    final tabs = panelTabs(m, files: doc.files, fileCount: fileCount);
    final current = effectivePanelTab(tab, m, files: doc.files);
    // A phone: the tabs keep the width, the sum is on the tab «Проводки».
    final glTotal = m?.glTotal;
    final summary =
        m == null ||
            m.gl.isEmpty ||
            DsBreakpoint.isPhone(MediaQuery.sizeOf(context).width)
        ? null
        : [
            'Проводок: ${m.gl.length}',
            if (glTotal != null) 'Сума: ${Fmt.amount(glTotal.amount)}',
          ].join(' · ');
    final selected = collapsed ? null : tabs.indexWhere((t) => t.id == current);
    return ColoredBox(
      key: const Key('postings-header'),
      color: scheme.surfaceContainerLow,
      child: AppTabBar(
        dense: true,
        leading: Padding(
          padding: const EdgeInsetsDirectional.only(
            start: DsSpace.md,
            end: DsSpace.xs,
          ),
          child: Icon(
            Icons.account_balance_outlined,
            size: DsSize.iconSm,
            color: scheme.onSurfaceVariant,
          ),
        ),
        tabs: [
          for (final t in tabs)
            AppTab(t.text, key: Key(_tabKey(t.id)), tooltip: t.tooltip),
        ],
        selected: selected == null || selected < 0 ? null : selected,
        onSelected: (i) => onTab(tabs[i].id),
        trailing: [
          if (summary != null)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 8),
              child: Text(
                summary,
                key: const Key('postings-summary'),
                style: TextStyle(
                  color: scheme.onSurfaceVariant,
                  fontFeatures: DsFont.tabularFigures,
                ),
              ),
            ),
          if (doc.key case final key? when doc.posted)
            ToolbarIconButton(
              key: const Key('postings-window'),
              tooltip: 'Результат проведення у вікні',
              dense: true,
              onPressed: () => context.push(
                AppRoutes.report(
                  'document_movements',
                  params: {'id': key.id},
                  run: true,
                ),
              ),
              icon: Icons.open_in_new,
            ),
          ToolbarIconButton(
            key: const Key('postings-toggle'),
            tooltip: withHostKey(
              context,
              collapsed ? 'Розгорнути панель' : 'Згорнути панель',
              const PrimaryActivator(LogicalKeyboardKey.keyD, shift: true),
            ),
            dense: true,
            onPressed: onToggleCollapsed,
            icon: collapsed ? Icons.expand_less : Icons.expand_more,
          ),
        ],
      ),
    );
  }

  static String _tabKey(String id) => switch (id) {
    PanelTabs.gl => 'panel-gl',
    PanelTabs.related => 'panel-related',
    PanelTabs.versions => 'panel-versions',
    PanelTabs.files => 'panel-files',
    _ => 'panel-reg-$id',
  };
}
