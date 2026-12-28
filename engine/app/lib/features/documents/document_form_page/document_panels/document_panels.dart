import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart' hide LoadingIndicator;

import '../../../../core/models/models.dart';
import '../../../../core/ui/async_view/async_view.dart';
import '../../../../core/ui/actions/action_host/action_host.dart';
import '../../../../core/ui/actions/app_commands.dart';
import '../../../../core/ui/ds/ds.dart';
import '../../../attachments/attachments_panel/attachments_panel.dart';
import 'panel_data.dart';
import 'panel_doc.dart';
import 'panel_message.dart';
import 'gl_entries_table/gl_entries_table.dart';
import 'register_movements_table/register_movements_table.dart';
import 'related_view/related_view.dart';
import 'versions_view/versions_view.dart';

/// Content of the bottom panel of a document form: GL entries, register
/// movements, linked documents or versions, with their empty states.
class DocumentPanels extends ConsumerWidget {
  const DocumentPanels({
    super.key,
    required this.doc,
    required this.tab,
    this.onPost,
    this.postKey = AppCommands.submitAndStay,
    this.onEscape,
    this.focusNode,
    this.onRestored,
    this.onSave,
    this.basedOnEntries,
  });

  final PanelDoc doc;

  /// The kinds of «Ввести на підставі» for «Створити на підставі…» of the
  /// empty «Пов'язані документи».
  final BasedOnEntries? basedOnEntries;

  /// Saves the document and returns its id (`null` if not saved); used by
  /// «Записати й додати файл» of a new document.
  final Future<String?> Function()? onSave;

  /// «Відновити цю версію…» succeeded: the form shows the returned
  /// document. Without it the form reloads on its change in the feed
  /// (`changes.since`).
  final ValueChanged<Document>? onRestored;

  /// Focus node of the table shown in the panel (Ctrl+Shift+D moves the
  /// focus there).
  final FocusNode? focusNode;

  /// The selected tab as stored ([effectivePanelTab] picks the shown one).
  final String? tab;

  /// «Провести» of a saved draft; the form stays open to show the postings.
  /// `null` hides the button.
  final VoidCallback? onPost;

  /// The key of [onPost], shown beside the button: Ctrl+Shift+Enter, or
  /// Ctrl+Enter with «Після проведення лишатися в документі».
  final SingleActivator postKey;

  /// Esc inside the panel: the form moves the focus back to its table.
  final VoidCallback? onEscape;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final movements = movementsOf(ref, doc);
    final current = effectivePanelTab(tab, movements?.value, files: doc.files);
    // The tab's position on the [PostingsHeader] strip: the content slides in
    // from that side, with the same motion as for every tab (AppTabSwitch).
    final place = panelTabs(
      movements?.value,
      files: doc.files,
    ).indexWhere((t) => t.id == current);
    final content = switch (current) {
      PanelTabs.files => AttachmentsPanel(
        key: const Key('document-attachments'),
        owner: doc.key?.id,
        ensureOwner: onSave,
        focusNode: focusNode,
      ),
      PanelTabs.related => _saved(
        (key) => RelatedView(
          panelKey: key,
          focusNode: focusNode,
          basedOnEntries: basedOnEntries,
        ),
      ),
      PanelTabs.versions => _saved(
        (key) => VersionsView(panelKey: key, doc: doc, onRestored: onRestored),
      ),
      _ => _movementsContent(context, ref, movements, current),
    };
    return Focus(
      canRequestFocus: false,
      skipTraversal: true,
      onKeyEvent: (node, event) {
        if (event is KeyDownEvent &&
            event.logicalKey == LogicalKeyboardKey.escape &&
            onEscape != null) {
          onEscape!();
          return KeyEventResult.handled;
        }
        return KeyEventResult.ignored;
      },
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (doc.dirty &&
              doc.posted &&
              current != PanelTabs.versions &&
              current != PanelTabs.files)
            const _StaleMovementsNote(),
          Expanded(
            child: AppTabSwitch(
              index: place < 0 ? null : place,
              child: content,
            ),
          ),
        ],
      ),
    );
  }

  Widget _saved(Widget Function(PanelKey key) view) {
    final key = doc.key;
    if (key == null) {
      // The key is shown for mouse input, not for touch.
      return Builder(
        builder: (context) => PanelMessage(
          key: const Key('panel-not-saved'),
          text: withHostKey(
            context,
            'Документ ще не записано',
            AppCommands.save,
          ),
        ),
      );
    }
    return view(key);
  }

  Widget _movementsContent(
    BuildContext context,
    WidgetRef ref,
    AsyncValue<DocMovements>? movements,
    String current,
  ) {
    if (!doc.postable) {
      return const PanelMessage(
        key: Key('panel-not-postable'),
        text:
            'Документ цього виду не проводиться: проводок і рухів регістрів '
            'немає',
      );
    }
    if (doc.isNew) {
      // The key is shown for mouse input, not for touch.
      return PanelMessage(
        key: const Key('panel-new'),
        text: AppCommands.withKey(
          context,
          "Проводки з'являться після проведення",
          postKey,
        ),
      );
    }
    if (movements == null) {
      return PanelMessage(
        key: const Key('panel-not-posted'),
        text: 'Документ не проведено.',
        action: onPost == null
            ? null
            : TextButton(
                key: const Key('panel-post'),
                onPressed: onPost,
                child: Text(AppCommands.withKey(context, 'Провести', postKey)),
              ),
      );
    }
    return AsyncView<DocMovements>(
      value: movements,
      compact: true,
      onRetry: () => ref.invalidate(docMovementsProvider(doc.movementsKey!)),
      data: (m) {
        if (m.isEmpty) {
          return const PanelMessage(
            key: Key('panel-no-movements'),
            text: 'Документ не формує проводок і рухів регістрів',
          );
        }
        if (current == PanelTabs.gl) {
          if (m.gl.isEmpty) {
            return const PanelMessage(
              key: Key('panel-no-gl'),
              text:
                  'Документ не формує бухгалтерських проводок — дивіться '
                  'рухи регістрів на вкладках праворуч',
            );
          }
          return GlEntriesTable(
            entries: m.gl,
            total: m.glTotal,
            doc: doc,
            focusNode: focusNode,
          );
        }
        final reg = m.registers.where((r) => r.register == current).firstOrNull;
        if (reg == null) return const SizedBox.shrink();
        return RegisterMovementsTable(movements: reg, focusNode: focusNode);
      },
    );
  }
}

/// The form has unsaved changes of a posted document: the panel shows the
/// movements of the saved version.
class _StaleMovementsNote extends StatelessWidget {
  const _StaleMovementsNote();

  @override
  Widget build(BuildContext context) => const NoticeBanner(
    key: Key('panel-stale'),
    tone: StatusTone.info,
    dense: true,
    strip: true,
    text:
        'Показано рухи збереженої версії; після перепроведення вони зміняться',
  );
}
