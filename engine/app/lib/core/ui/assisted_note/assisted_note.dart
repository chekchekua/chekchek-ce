import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../actions/app_commands.dart';
import '../ds/ds.dart';
import '../editor_pause.dart';

/// «Помічник заповнив 2 поля · Повернути, як було (Ctrl+Z)»: a module put
/// values into the form, and the button or Ctrl+Z restores the form exactly as
/// it was before them. The marked fields stay marked until the save.
class AssistedNote extends StatelessWidget {
  const AssistedNote({super.key, required this.text, required this.onUndo});

  final String text;
  final VoidCallback onUndo;

  static const undoKey = PrimaryActivator(LogicalKeyboardKey.keyZ);
  static const undoButtonKey = Key('assisted-undo');

  @override
  Widget build(BuildContext context) => NoticeBanner(
    key: const Key('assisted-note'),
    tone: StatusTone.info,
    icon: Icons.edit_note,
    strip: true,
    dense: true,
    text: text,
    actions: [
      TextButton.icon(
        key: undoButtonKey,
        onPressed: onUndo,
        icon: const Icon(Icons.undo),
        label: Text(
          AppCommands.withKey(context, 'Повернути, як було', undoKey),
        ),
      ),
    ],
  );
}

/// The Ctrl+Z of [AssistedNote] for the keys of the form ([Focus.onKeyEvent]):
/// [undo] restores the form as it was before the last change of a module, or
/// `null` if there is nothing to restore. In a text field it works only in a
/// field of the form with nothing typed into it since (the panel puts the
/// cursor into the field it filled, with its text selected). A field typed
/// into, a search of a reference, a cell being edited and a separate text field
/// undo their own typing.
KeyEventResult undoAssistedOnKey(KeyEvent event, VoidCallback? undo) {
  if (undo == null || event is! KeyDownEvent) return KeyEventResult.ignored;
  final hw = HardwareKeyboard.instance;
  final z =
      event.logicalKey == LogicalKeyboardKey.keyZ ||
      event.physicalKey == PhysicalKeyboardKey.keyZ;
  if (!z || !AppCommands.primaryHeld || hw.isShiftPressed || hw.isAltPressed) {
    return KeyEventResult.ignored;
  }
  // A text field with its own typing undoes it. A user's edit after the change
  // removes the offer by itself, but a search or a value not yet reported does
  // not.
  if (focusInText()) {
    final focus = FocusManager.instance.primaryFocus;
    if (focus == null || !EditorPause.untypedAt(focus)) {
      return KeyEventResult.ignored;
    }
  }
  undo();
  return KeyEventResult.handled;
}
