part of 'shell_dock_area.dart';

/// The keyboard between the page and a panel: the typing caught while a panel
/// opens, the way back to the field.
extension _DockFocus on ShellDockAreaState {
  /// [node] is inside this shell (not in a dialog over it).
  bool _inShell(FocusNode node) =>
      node.context?.findAncestorStateOfType<ShellDockAreaState>() == this;

  /// Whether the node is in the panel, or is the one that holds the keyboard
  /// while the panel is built.
  bool _inPanel(FocusNode node) =>
      node == _catcher || node == _scope || node.ancestors.contains(_scope);

  /// Whether the node belongs to the page that the shell shows (not the top
  /// bar, the menu or a dialog): the focus goes back to it from the panel.
  bool _inPage(FocusNode node) {
    final pages = _pageNavigator()?.focusNode;
    return pages != null && (node == pages || node.ancestors.contains(pages));
  }

  /// The page editor that the keyboard is leaving for the panel steps aside and
  /// records how to come back ([EditorPause]).
  void _rememberReturn() {
    final focus = FocusManager.instance.primaryFocus;
    if (focus == null || _inPanel(focus) || !_inPage(focus)) return;
    _lastPage = focus;
    _comeBack = EditorPause.pause(focus);
  }

  /// Gives the keyboard to the panel in its key handler, before the panel is
  /// built: the [_catcher] takes it immediately and keeps what is typed
  /// ([_typed]) until the first focus of the panel gets it.
  void _catchTyping() {
    _typed.clear();
    _holding = true;
    _personActed = false;
    _reclaims = 0;
    _catcher.requestFocus();
  }

  KeyEventResult _onCaughtKey(FocusNode node, KeyEvent event) {
    if (_collect(event)) return KeyEventResult.handled;
    // The keyboard is held for a panel over a dialog: no key is for the shell's
    // own panel.
    if (_overCatching) return KeyEventResult.ignored;
    if (event is KeyDownEvent || event is KeyRepeatEvent) {
      // Any other key is the user's own (Esc, Tab, a key of a page).
      _personActed = true;
    }
    return _onKey(node, event);
  }

  void _giveTyped(FocusNode node) {
    final edit = EditorPause.editableOf(node);
    if (edit == null || !edit.mounted || _typed.isEmpty) return;
    final typed = takeTyped();
    final value = edit.textEditingValue;
    final selection = value.selection.isValid
        ? value.selection
        : TextSelection.collapsed(offset: value.text.length);
    edit.userUpdateTextEditingValue(
      TextEditingValue(
        text: value.text.replaceRange(selection.start, selection.end, typed),
        selection: TextSelection.collapsed(
          offset: selection.start + typed.length,
        ),
      ),
      SelectionChangedCause.keyboard,
    );
  }

  /// After the panel is built, moves the focus into it, unless its content has
  /// taken it by itself (`autofocus`, applied after the frame, hence the
  /// microtask) or the user has moved it elsewhere meanwhile (Esc, a click).
  void _focusAfterFrame() {
    // On its way in: once it is in place ([_onMotion]).
    if (_motion.status == AnimationStatus.forward) {
      _focusWhenIn = true;
      return;
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      scheduleMicrotask(() {
        if (mounted && isShown && _catcher.hasPrimaryFocus) _focusFirst();
      });
    });
  }

  void _focusFirst() {
    if (_scope.context == null) return;
    final first = OrderedTraversalPolicy().findFirstFocus(
      _scope,
      ignoreCurrentFocus: true,
    );
    (first ?? _scope).requestFocus();
  }

  /// Returns the focus to the screen: the page editor that the keyboard left
  /// comes back as it was ([EditorPause]: a field with its caret and selection,
  /// a table part cell, a reference field with its search). Whatever it does,
  /// the keyboard does not stay in the panel: with no editor to return to, the
  /// page that the shell shows gets it (its navigator gives it to the node that
  /// its page had focused).
  void _returnFocus() {
    _holding = false;
    _typed.clear();
    final back = _comeBack;
    _comeBack = null;
    if (back != null) {
      back.comeBack();
    } else {
      _focusPage();
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final focus = FocusManager.instance.primaryFocus;
      if (mounted && (focus == null || _inPanel(focus))) _focusPage();
    });
    WidgetsBinding.instance.scheduleFrame();
  }

  void _focusPage() {
    final navigator = _pageNavigator();
    if (navigator != null) {
      navigator.focusNode.requestFocus();
    } else {
      _scope.unfocus(disposition: UnfocusDisposition.previouslyFocusedChild);
    }
  }

  /// The navigator of the pages inside [ShellDockArea.child].
  NavigatorState? _pageNavigator() {
    final known = _navigator;
    if (known != null && known.mounted) return known;
    NavigatorState? found;
    void visit(Element e) {
      if (found != null) return;
      if (e is StatefulElement && e.state is NavigatorState) {
        found = e.state as NavigatorState;
        return;
      }
      e.visitChildElements(visit);
    }

    if (mounted) context.visitChildElements(visit);
    return _navigator = found;
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final keys = HardwareKeyboard.instance;
    if (ShellKeys.dockWider.accepts(event, keys)) {
      _resizeBy(ShellDockArea.step);
      return KeyEventResult.handled;
    }
    if (ShellKeys.dockNarrower.accepts(event, keys)) {
      _resizeBy(-ShellDockArea.step);
      return KeyEventResult.handled;
    }
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    if (AppCommands.back.accepts(event, keys)) {
      // The focus returns to the screen; the form under the panel stays.
      if (_overlay) {
        close();
      } else {
        _returnFocus();
      }
      return KeyEventResult.handled;
    }
    // «Назад» and «Вперед» of the page are not the panel's.
    if (AppCommands.backAlt.accepts(event, keys) ||
        const SingleActivator(
          LogicalKeyboardKey.arrowRight,
          alt: true,
        ).accepts(event, keys)) {
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }
}

/// Whether [node] is still on screen, that is, its element is mounted (a node
/// that its owner keeps after its page is gone holds a dead context).
bool _mounted(FocusNode node) {
  final context = node.context;
  return context is Element && context.mounted;
}
