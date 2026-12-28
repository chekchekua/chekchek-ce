part of 'shell_dock_area.dart';

/// A panel opened over a dialog: its own route, and the typing that goes back to
/// the field of the dialog.
extension _DockOverDialogs on ShellDockAreaState {
  /// Shows the panel [dock] over the open dialogs, as a separate dialog at the
  /// right edge ([ShellDockArea], «Over a dialog»).
  ///
  /// As when opened from the page, the panel gets the keyboard immediately (the
  /// [_catcher] holds what is typed until the panel's holder and then its field
  /// take it), and the dialog field that the keyboard left steps aside
  /// ([EditorPause]) and comes back with its text, caret and selection when the
  /// panel closes.
  Future<void> _openOverDialog(ShellDock dock) async {
    if (_closeOverDialog != null) return;
    // The panel went away a moment ago and what was typed since waits: it
    // is the dialog's, not the new panel's.
    _settleLeaving?.call();
    final focus = FocusManager.instance.primaryFocus;
    final back = focus == null || _inShell(focus)
        ? null
        : EditorPause.pause(focus);
    final kept = EditorPause.editableOf(focus)?.textEditingValue;
    // What the page scope under the dialogs had focused (the field the dialog
    // was opened from): when the dialog closes, it gives the keyboard back to
    // that, not to the [_catcher] that held it for the panel.
    final under = _catcher.enclosingScope?.focusedChild;
    _typed.clear();
    _overCatching = true;
    _catcher.requestFocus();
    ModalRoute<Object?>? panelRoute;
    VoidCallback? closeThis;
    // Whether the panel is up, so that the dock key closes it. A build of the
    // route on its way out (it rebuilds while it leaves) must not set the
    // closer again, or the next press of the dock key would open nothing.
    var up = true;
    var closed = false;

    // Once the panel's route is gone, the dialog field has its caret back, and
    // what was typed meanwhile goes into it.
    var settledOnce = false;
    void settled() {
      if (!mounted || settledOnce) return;
      settledOnce = true;
      _settleLeaving = null;
      _overLeaving = false;
      _forgetCatcher(under);
      _applyLeaving();
      _leaveField = null;
      _leaveKept = null;
      _leaveRebase = false;
    }

    void comeBack() {
      if (closed) return;
      closed = true;
      _overCatching = false;
      _typed.clear();
      _backTyped.clear();
      _leaveField = focus;
      _leaveKept = kept;
      _leaveRebase = false;
      _overLeaving = true;
      _settleLeaving = settled;
      back?.comeBack();
      final motion = panelRoute?.animation;
      void after() => WidgetsBinding.instance
        ..addPostFrameCallback((_) => scheduleMicrotask(settled))
        ..scheduleFrame();
      if (motion == null || motion.isDismissed) {
        after();
        return;
      }
      void gone(AnimationStatus status) {
        if (status != AnimationStatus.dismissed) return;
        motion.removeStatusListener(gone);
        after();
      }

      motion.addStatusListener(gone);
    }

    BackLayer? routeLayer;
    try {
      // The route of the panel is a layer in a browser (`showAppDialog`):
      // the layers of its content are inside that one.
      final before = BackLayers.last;
      final shown = showAppDialog<void>(
        context,
        motion: (
          open: DsMotion.of(context, DsDuration.dockOpen),
          close: DsMotion.of(context, DsDuration.dockClose),
        ),
        builder: (dialog) {
          panelRoute = ModalRoute.of(dialog);
          // Only the panel itself: a dialog that it opened over it closes
          // first.
          void close() {
            if (!dialog.mounted) return;
            if (ModalRoute.of(dialog)?.isCurrent ?? false) {
              // The next key of the dock opens the panel again, even before
              // this one has gone.
              up = false;
              if (identical(_closeOverDialog, close)) _closeOverDialog = null;
              Navigator.of(dialog).pop();
              // Right away, not after the panel is gone: the next key belongs
              // to the dialog.
              comeBack();
            }
          }

          closeThis = close;
          if (up) _closeOverDialog = close;
          return _DockOverDialog(
            dock: dock,
            onClose: close,
            onKey: _onOverKey,
            onHeld: () => _overCatching = false,
            giveTyped: _giveTyped,
          );
        },
      );
      final layer = BackLayers.last;
      if (!identical(layer, before)) {
        routeLayer = _overDialogLayer = layer;
        _syncInner();
      }
      await shown;
    } finally {
      if (routeLayer != null && identical(_overDialogLayer, routeLayer)) {
        _overDialogLayer = null;
        _syncInner();
      }
      // Not the closing of a panel opened again meanwhile.
      up = false;
      if (identical(_closeOverDialog, closeThis)) _closeOverDialog = null;
      // Closed by Esc, «назад» or the scrim.
      comeBack();
    }
  }

  /// After holding the keyboard for a panel over a dialog, the [_catcher] is
  /// now the last focus of the page scope. This puts [under], the node that the
  /// scope had before, back in its place without moving the keyboard (a focus
  /// request marks the scopes immediately, and only the last request moves the
  /// keyboard), so that the dialog under it, on closing, gives the keyboard
  /// back to the field it was opened from.
  void _forgetCatcher(FocusNode? under) {
    final scope = _catcher.enclosingScope;
    final now = FocusManager.instance.primaryFocus;
    if (scope == null ||
        now == null ||
        _catcher.hasFocus ||
        !identical(scope.focusedChild, _catcher) ||
        under == null ||
        identical(under, _catcher) ||
        under.context == null ||
        !under.canRequestFocus) {
      return;
    }
    under.requestFocus();
    now.requestFocus();
  }

  /// A key that the holder of a panel over a dialog receives: a character goes
  /// into [_typed]; other keys are not the panel's yet.
  KeyEventResult _onOverKey(FocusNode node, KeyEvent event) =>
      _collect(event) ? KeyEventResult.handled : KeyEventResult.ignored;

  /// [event] typed a character or took one back: [_typed] has it.
  bool _collect(KeyEvent event) => _collectInto(_typed, event);

  /// [event] typed a character or is a key of editing ([_editKeys]): kept
  /// in [_backTyped] while a panel over a dialog is going away.
  bool _collectBack(KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) return false;
    final keys = HardwareKeyboard.instance;
    final plain =
        !keys.isControlPressed && !keys.isAltPressed && !keys.isMetaPressed;
    if (!plain) return false;
    final edit = ShellDockAreaState._editKeys[event.logicalKey];
    final ch = event.character;
    final typed =
        edit == null &&
        ch != null &&
        ch.isNotEmpty &&
        ch.codeUnitAt(0) >= 0x20 &&
        ch.codeUnitAt(0) != 0x7f;
    if (!typed && (edit == null || keys.isShiftPressed)) return false;
    if (_leaveRebase) {
      // After a key the edits do not know: from the field as it left it.
      _leaveRebase = false;
      _leaveField = FocusManager.instance.primaryFocus;
      _leaveKept = EditorPause.editableOf(_leaveField)?.textEditingValue;
    }
    _backTyped.add(typed ? ch : edit!);
    return true;
  }

  /// Applies the edits kept so far to the field ([afterLeaving]); keeping
  /// continues from the field's resulting state.
  void _applyLeaving() {
    final edits = [..._backTyped];
    _backTyped.clear();
    final field = FocusManager.instance.primaryFocus;
    // Nothing was typed since a key that the edits do not handle: leave the
    // field as it is.
    if (field == null || (edits.isEmpty && _leaveRebase)) return;
    final edit = EditorPause.editableOf(field);
    final kept = _leaveKept;
    if (edit == null || kept == null) {
      // No text field to compare with: the characters that were kept and
      // not taken back go in as they are.
      final typed = applyTyped('', edits);
      if (typed.isEmpty) return;
      _typed
        ..clear()
        ..write(typed);
      _giveTyped(field);
      return;
    }
    // One approach for every key. A browser gives an ordinary field its
    // characters through a page input that comes back before the panel's route
    // is gone, so that field took some of them itself, at its caret; the Ctrl+K
    // search gets its input only afterwards and took none. Neither took editing
    // keys (the area kept them). So the field becomes the result of applying
    // all the keys to its state when they began.
    final now = edit.textEditingValue;
    final result = afterLeaving(kept: kept, now: now.text, edits: edits);
    _leaveKept = result ?? now;
    if (result == null || result == now) return;
    if (result.text == now.text) {
      edit.widget.controller.selection = result.selection;
      return;
    }
    edit.userUpdateTextEditingValue(result, SelectionChangedCause.keyboard);
  }

  /// [event] typed a character or took one back: [into] has it.
  bool _collectInto(StringBuffer into, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) return false;
    final keys = HardwareKeyboard.instance;
    final plain =
        !keys.isControlPressed && !keys.isAltPressed && !keys.isMetaPressed;
    final ch = event.character;
    if (plain && ch != null && ch.isNotEmpty && ch.codeUnitAt(0) >= 0x20) {
      if (ch.codeUnitAt(0) != 0x7f) {
        into.write(ch);
        return true;
      }
    }
    if (plain && event.logicalKey == LogicalKeyboardKey.backspace) {
      final text = into.toString();
      into
        ..clear()
        ..write(text.isEmpty ? '' : text.substring(0, text.length - 1));
      return true;
    }
    return false;
  }

  /// Handles a dock action key ([DockKey]) while a dialog is open: the panel
  /// opens over the dialog, as with the dock key, and the action runs. In a
  /// panel over a dialog (or in a question of the panel) the key belongs to its
  /// content; a field that hides what is typed keeps it.
  bool _onDockKeyOverDialog(KeyEvent event) {
    for (final dock in widget.docks) {
      for (final key in dock.keys) {
        if (!ShellKeys.acceptsByPlace(key.activator, event)) continue;
        final focus = FocusManager.instance.primaryFocus;
        // The focus is in the shell: the shell's own keys handle it.
        if (focus?.context?.findAncestorStateOfType<ShellDockAreaState>() ==
            this) {
          return false;
        }
        if (_closeOverDialog != null ||
            dialogOfPanel ||
            EditorPause.hidesInput(focus)) {
          return false;
        }
        unawaited(_openOverDialog(dock));
        key.run(ref);
        return true;
      }
    }
    return false;
  }
}
