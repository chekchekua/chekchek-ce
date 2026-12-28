import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/gestures.dart'
    show DragStartBehavior, GestureBinding, PointerDownEvent, PointerEvent;
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import '../../../core/providers.dart';
import '../../../core/ui/actions/app_commands.dart';
import '../../../core/ui/app_dialog/app_dialog.dart';
import '../../../core/ui/ds/ds.dart';
import '../../../core/ui/editor_pause.dart';
import '../../../core/ui/input_mode/input_mode.dart';
import '../../../core/ui/page_frame/compact_window.dart';
import '../../../core/ui/split_pane/split_pane.dart';
import '../../../core/ui/tab_order.dart';
import '../../../core/ui_prefs.dart';
import '../shell_keys.dart';
import '../shell_slots.dart';
import '../../../core/ui/actions/page_back_keys/back_layers.dart';

part 'dock_focus.dart';
part 'dock_layer.dart';
part 'dock_over_dialog.dart';
part 'dock_store.dart';
part 'dock_width.dart';

/// The body of the shell: [child] (the side menu, the top bar and the page)
/// and, at its right edge, the open dock of a module ([ShellDock], slot
/// `shell.dock`) over the full window height. The shell builds it only when a
/// module adds a dock; otherwise none of it is in the tree.
///
/// * **Beside the page.** The page gives the panel its width immediately (the
///   rule «увесь інтерфейс займає всю площу вікна»), and the menu, the top bar
///   and the page lay out as in a window narrower by the panel: they choose
///   their layout by the window width (`DsBreakpoint`, menu labels from 1100
///   px), so [child] gets that width as the size of its `MediaQuery`. The user
///   drags the panel edge; with the edge focused (a click), ← and → change the
///   width by 5 % of the area, and Alt+Shift+← and Alt+Shift+→ do the same from
///   anywhere in the panel ([ShellKeys.dockWider]). The width stays between
///   [minWidth] and whatever leaves the page [minMain].
/// * **Over the page.** In a phone-sized window ([CompactWindow]), or when the
///   page would keep less than [minMain] beside the panel, the panel lies over
///   the page, [overlayWidth] wide (the whole window on a phone), behind a
///   scrim: a tap on the scrim, Esc and «назад» close it, like a dialog. A
///   panel over the page is a «назад» layer ([BackLayers]): the layers close in
///   the reverse order of opening (a dialog over the panel, then the panel,
///   then the «☰» drawer under it), and the shell keeps one browser history
///   entry for all of them (`PageBackKeys`). What the content lays over itself
///   (a list of conversations) registers inside the panel
///   ([ShellDockArea.openLayer]) and closes before it. A panel left open while
///   the window was wide stays over the page when the window narrows; one
///   restored from the preferences waits for its key (a phone does not start
///   covered).
/// * **Persistence.** The panel's share of the width and whether it is open are
///   saved like form dividers (`ui.prefs` `split.shell.dock.<id>`,
///   `{"f": …, "c": …}`, [SplitPrefs]): after a reload the same panel is open
///   at the same share. Opening and closing are saved immediately; a width is
///   saved once it has not changed for [saveDelay], and only if it differs from
///   the saved value.
/// * **By itself** ([ShellDock.start]). A dock may be open before the user asks
///   for it: only beside the page, in a window at least [DockStart.opensFrom]
///   wide, on a device whose main pointer is not a finger. It takes no focus
///   and adds no «назад» layer. When there is no room for it (the window has
///   narrowed), it is not on screen, and it is back when the window widens,
///   until the user works in it: then it is a panel they opened. What the user
///   then does with it (closing it, its width) is kept in the browser
///   ([browserKey]), nothing in `ui.prefs`; once closed, it does not open by
///   itself again, whether after a reload, a new login or in another database.
/// * **Keys.** A dock's key takes the keyboard immediately: what is typed while
///   the panel is being built is kept and goes into the field that the panel
///   focuses (the first focusable of its content in Tab order, or the one that
///   the content focuses itself with `autofocus`); nothing typed after the key
///   goes into the page. Content whose first focus is not a text field takes
///   the typed text with [ShellDockArea.takeTyped]. Pressing the key in the
///   open panel closes it. Esc in the panel returns the focus to the page field
///   it came from, with its caret and selection (a panel over the page also
///   closes), and never closes the form under it; Alt+← and Alt+→ in the panel
///   do nothing to the page. Tab cycles through the panel: its content, then
///   its header.
/// * **Motion** (the panel appears with a smooth, unhurried animation). The
///   panel slides in from the right edge over [DsDuration.dockOpen]
///   ([DsMotion.dockCurve]) and back over [DsDuration.dockClose]
///   ([DsMotion.dockReverseCurve]); only its offset moves, and its width never
///   changes on the way. Beside the page, the page takes the narrower window as
///   the motion starts and the panel slides into the space it made (on closing,
///   the page takes the whole window immediately, under the departing panel),
///   so the page is laid out once, not on every frame. Over the page, the scrim
///   fades in with it. The focus moves into the panel when the motion has ended
///   (on a phone, a field focused earlier would raise the keyboard under a
///   moving panel); what is typed meanwhile waits for it, as above. With system
///   animations off (`MediaQuery.disableAnimations`), the panel is in place
///   immediately. A panel saved as open is in place at startup without motion.
/// * **A phone**: the panel covers the window. «←» («Назад») at the start of
///   its header takes the user back to where they opened it from, as on a
///   phone's dialog page; elsewhere «Закрити панель» is at the end.
/// * **Over a dialog** (the dock button stays available over a dialog,
///   `TopBar`): the key or the button of a dock that is not on screen opens the
///   panel over the dialog, as a separate dialog at the right edge (the whole
///   window of a phone) with the same header and content ([ShellDock.build]).
///   Esc, «←», «назад», the scrim and the dock key close it, leaving the dialog
///   under it as it was. It moves like every dialog (`showAppDialog`).
class ShellDockArea extends ConsumerStatefulWidget {
  const ShellDockArea({super.key, required this.docks, required this.child});

  /// The docks of the modules (`ShellContributions.docks`), not empty.
  final List<ShellDock> docks;

  /// The top bar and the page.
  final Widget child;

  /// The minimum width of a panel beside the page.
  static const double minWidth = 280;

  /// The least that a panel beside the page leaves to the menu and the page:
  /// the narrow tablet window ([DsBreakpoint.narrowTablet]), from which the
  /// shell and its pages use their wide layout, so a page beside the panel
  /// never uses the narrow one. With less room the panel goes over the page;
  /// the widest panel beside the page is the window width minus this.
  static const double minMain = DsBreakpoint.narrowTablet;

  /// A width kept still this long is written to `ui.prefs`.
  static const saveDelay = Duration(milliseconds: 500);

  /// The width of a panel opened for the first time.
  static const double initialWidth = 360;

  /// The width of the panel over the page (no wider than the window).
  static const double overlayWidth = 420;

  /// The width of the draggable edge, the same as that of a form divider.
  static const double handleWidth = SplitPane.dividerSize;

  /// The resize step for ← → on the edge and for Alt+Shift+← →, as a share of
  /// the area.
  static const double step = 0.05;

  /// The `ui.prefs` id of the dock [id]: `split.shell.dock.<id>`.
  static String prefId(String id) => 'shell.dock.$id';

  /// The browser storage key of a dock that opens by itself ([ShellDock.start])
  /// on the server [server]; it holds the same value as `ui.prefs` would. It is
  /// not a `ui.pref.` key, because those belong to one database and are removed
  /// with it (`forgetLayoutPrefs`).
  static String browserKey(String id, String server) =>
      'shell.dock.$id@$server';

  /// Opens the dock [id] of the shell around [context] (a page, the top bar).
  /// From a dialog, which is beside the shell and not in it (an item card
  /// opened from a field, with an action next to its error message), it opens
  /// the dock of the on-screen shell over the dialog. Returns `false` if there
  /// is no such shell or dock.
  static bool open(BuildContext context, String id) =>
      _of(context)?.open(id) ?? false;

  /// Opens the dock [id], or closes it when it is open.
  static void toggle(BuildContext context, String id) =>
      _of(context)?.toggle(id);

  /// Whether a panel covers the page that [context] is in (a phone, a narrow
  /// window). Anything the page draws over the whole window (a root overlay
  /// entry) then steps aside, since it would be above the panel too. The
  /// context is rebuilt when this changes; `false` outside the area.
  static bool isOverPage(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<_UnderDock>()?.under ?? false;

  static ShellDockAreaState? _of(BuildContext context) =>
      context.findAncestorStateOfType<ShellDockAreaState>() ??
      ShellDockAreaState._shown;

  /// Returns what was typed between the dock key and its first focus, when that
  /// focus is not a text field (a text field receives it by itself), and
  /// empties it. For the content of the dock around [context].
  static String takeTyped(BuildContext context) =>
      context.findAncestorStateOfType<ShellDockAreaState>()?.takeTyped() ?? '';

  /// Registers a «назад» layer that the content of the dock around [context]
  /// lays over itself (a list of conversations, a sheet): «назад» closes it
  /// ([onBack]) before the panel. Call this when the layer opens, and
  /// [DockLayer.close] when it closes (including by «назад») and when the
  /// content is disposed (`dispose`):
  ///
  /// ```dart
  /// _layer = ShellDockArea.openLayer(context, onBack: _closeList);
  /// _layer?.close(); _layer = null;
  /// ```
  ///
  /// The layer takes «назад» when the panel does: over the page (a phone, a
  /// narrow window) or over a dialog (in a browser). Beside the page, like the
  /// panel, it adds no browser history entry, and «назад» belongs to the page.
  /// The layer goes away with the panel, and when the program goes to another
  /// page, the panel closes and takes it along. Outside a shell this does
  /// nothing.
  static DockLayer openLayer(
    BuildContext context, {
    required VoidCallback onBack,
  }) {
    final area = _of(context);
    if (area == null) return DockLayer._(null, context, onBack, false);
    return area._openLayer(context, onBack);
  }

  @override
  ConsumerState<ShellDockArea> createState() => ShellDockAreaState();
}

/// A layer of «назад» inside the panel of a dock ([ShellDockArea.openLayer]).
final class DockLayer {
  DockLayer._(this._area, this._context, this._onBack, this._overDialog);

  final ShellDockAreaState? _area;

  /// The content that laid the layer. If it leaves the screen without [close]
  /// (a module that forgot its `dispose`), the layer is closed the next time
  /// the panel counts its layers, and it takes no «назад».
  final BuildContext _context;

  final VoidCallback _onBack;

  /// Inside the panel over a dialog, not in the shell.
  final bool _overDialog;

  /// Its layer of [BackLayers] while the panel is one.
  BackLayer? _layer;

  bool _open = true;

  /// Whether the layer is open (it has not closed).
  bool get isOpen => _open;

  /// «Назад» has reached this layer: whatever laid it closes it, and if the
  /// content does not call [close], the layer is closed anyway, so «назад»
  /// never gets stuck on it. If the content is already gone without closing it,
  /// nothing of the content is called, and «назад» goes on to the layer under
  /// it (the panel).
  void _back() {
    if (!_context.mounted) {
      close();
      BackLayers.closeTop();
      return;
    }
    _onBack();
    close();
  }

  /// Call when the layer closes (by «назад», a choice or a tap beside it) or
  /// when the content that laid it goes away.
  void close() {
    if (!_open) return;
    _open = false;
    _layer?.close();
    _layer = null;
    _area?._inner.remove(this);
  }
}

class ShellDockAreaState extends ConsumerState<ShellDockArea>
    with SingleTickerProviderStateMixin {
  /// The shell on screen (only one at a time), which dialogs reach through
  /// [ShellDockArea.open].
  static ShellDockAreaState? _shown;

  /// The open dock (also one restored and not yet shown over the page).
  String? _open;

  /// The panel's animation: 0 is beyond the right edge, 1 is in place.
  late final AnimationController _motion = AnimationController(
    vsync: this,
    duration: DsDuration.dockOpen,
    reverseDuration: DsDuration.dockClose,
  )..addStatusListener(_onMotion);

  late final CurvedAnimation _curve = CurvedAnimation(
    parent: _motion,
    curve: DsMotion.dockCurve,
    reverseCurve: DsMotion.dockReverseCurve,
  );

  late final Animation<Offset> _slide = _curve.drive(
    Tween(begin: const Offset(1, 0), end: Offset.zero),
  );

  /// The dock going back to the edge after it was closed: drawn until its
  /// motion ends, out of reach of the pointer and the keyboard.
  String? _leaving;

  /// Set when the focus should move into the panel once its motion has ended.
  bool _focusWhenIn = false;

  /// Closes the panel that is over a dialog ([_openOverDialog]); `null` if
  /// there is none.
  VoidCallback? _closeOverDialog;

  /// Whether the [_catcher] holds the keyboard for a panel opening over a
  /// dialog, until the panel's own holder takes it ([_DockOverDialog]): what is
  /// typed goes into [_typed], and nothing goes back into the dialog.
  bool _overCatching = false;

  /// Whether a panel over a dialog is closing. Characters typed meanwhile are
  /// kept ([_backTyped]) until the panel's route is gone and the dialog field
  /// has its input again, then inserted at its caret (in a browser the field
  /// accepts typed text only once the panel's route has left, about 200 ms, and
  /// the keys of that time would be lost).
  bool _overLeaving = false;

  /// The edits typed meanwhile, in order: a character (`String`) or an editing
  /// key ([TextEdit]: Backspace, Delete, ← →, Home, End). None of these may be
  /// ignored or end the keeping too early, or the characters after it would be
  /// lost.
  final _backTyped = <Object>[];

  /// The field that receives the edits, and its state when they began: the
  /// dialog field when the panel opened or, after a key that the edits do not
  /// handle (Tab, Enter), the field focused at that point.
  FocusNode? _leaveField;
  TextEditingValue? _leaveKept;

  /// A key the edits do not know went to the field: the next edit begins
  /// from the field as that key left it.
  bool _leaveRebase = false;

  /// Applies what was kept while a panel over a dialog was closing to the
  /// dialog field immediately, for when the panel opens again before its route
  /// is gone.
  VoidCallback? _settleLeaving;

  /// Dialogs from this level up ([DialogHost.openCount]) were opened by the
  /// on-screen panel itself (its consent question, a rename): the first of them
  /// was opened from inside the panel. 0 means none.
  int _panelDialogsFrom = 0;

  /// The docks' shares of the area (stored or set in this session).
  final _fractions = <String, double>{};

  /// Whether the user has opened, closed or resized a dock in this session;
  /// values restored from the database later then do not override it.
  bool _touched = false;

  /// The open dock has been on the screen: a panel over the page is drawn
  /// only after that (see [ShellDockArea], «Over the page»).
  bool _shownOnce = false;

  /// Whether the open dock opened by itself ([ShellDock.start]): the user has
  /// neither opened it nor worked in it yet.
  bool _byItself = false;

  /// The narrowest window for the dock [_byItself].
  double _itselfFrom = 0;

  /// Whether the self-opened dock ([_byItself]) had no room beside the page in
  /// the last layout, so it is not on screen.
  bool _noRoom = false;

  /// From the last layout: the width of the area and whether the panel is over
  /// the page.
  double _area = 0;
  bool _overlay = false;

  /// The focus scope of the panel: its content and its header.
  final _scope = FocusScopeNode(debugLabel: 'ShellDock');
  final _handleFocus = FocusNode(
    debugLabel: 'ShellDock edge',
    skipTraversal: true,
  );

  /// Holds the keyboard from the dock key until the panel is built and focused,
  /// so that nothing typed in between goes into the page.
  final _catcher = FocusNode(
    debugLabel: 'ShellDock typed ahead',
    skipTraversal: true,
  );

  /// What was typed while the [_catcher] held the keyboard.
  final _typed = StringBuffer();

  /// The page focus node that the user last worked in.
  FocusNode? _lastPage;

  /// The page editor that the keyboard left for the panel ([EditorPause]). Esc
  /// and closing the panel bring it back as it was; if the user goes elsewhere
  /// on the page, it is left to finish closing.
  PausedEditor? _comeBack;

  /// Whether the [_catcher] is holding the keyboard for the panel: from the
  /// panel key until its field has the focus, or while the browser goes back
  /// over the layers' history entry that the panel left ([_giveBackTo]).
  bool _holding = false;

  /// Whether the user clicked or pressed a key while the catcher held the
  /// keyboard; if so, a focus move elsewhere is the user's. Focus taken by the
  /// program meanwhile (an editor that starts after its frame, a page that
  /// focuses itself) goes back to the catcher.
  bool _personActed = false;
  int _reclaims = 0;

  /// The panel field that gets the keyboard back after the browser has gone
  /// back over the layers' history entry (the panel moved from over the page to
  /// beside it).
  FocusNode? _giveBackTo;
  Timer? _giveBackTimer;

  /// The text and caret of [_giveBackTo] when the hold began: a field that
  /// selects all on focus (web, desktop) would otherwise let the next character
  /// replace what is typed in the panel.
  TextEditingValue? _giveBackValue;

  bool _hover = false;
  bool _dragging = false;

  /// How far from the edge's centre the drag took it.
  double _grab = 0;

  /// The open dock, or `null`.
  String? get openDock => _open;

  /// Whether the open panel is on the screen now.
  bool get isShown =>
      _dockOf(_open) != null &&
      (_byItself ? !_noRoom : !_overlay || _shownOnce);

  /// Whether the panel is over the page (as of the last layout).
  bool get isOverlay => _overlay;

  /// Whether the panel is on its way in or out.
  bool get isMoving => _motion.isAnimating;

  /// Whether the panel of the dock [id] is on the screen now.
  bool shows(String id) => isShown && _open == id;

  /// Whether a dock panel is over a dialog now.
  bool get isOverDialog => _closeOverDialog != null;

  /// Whether the open dialog was opened by the on-screen panel (its own
  /// question); the dock key and button then do not open a second panel over
  /// it.
  bool get dialogOfPanel =>
      _panelDialogsFrom > 0 &&
      DialogHost.openCount.value >= _panelDialogsFrom &&
      isShown;

  /// Called when a dialog opens from [opener]: a dialog opened from inside the
  /// on-screen panel belongs to the panel, as do the dialogs over it.
  void _onOpening(BuildContext opener) {
    if (_panelDialogsFrom > 0 || !isShown) return;
    final mark = opener.findAncestorWidgetOfExactType<_PanelContent>();
    if (mark != null && identical(mark.area, this)) {
      _panelDialogsFrom = DialogHost.openCount.value + 1;
    }
  }

  /// Notices that the panel's dialogs have been closed.
  void _onDialogs() {
    if (DialogHost.openCount.value < _panelDialogsFrom) _panelDialogsFrom = 0;
  }

  /// Whether the focus is in the panel.
  bool get hasFocus => _scope.hasFocus;

  /// The share of the area the dock [id] takes beside the page.
  double fractionOf(String id) =>
      _fractions[id] ??
      (_area > 0 ? ShellDockArea.initialWidth / _area : 0.3).clamp(0.0, 1.0);

  @override
  void initState() {
    super.initState();
    _shown = this;
    _restore();
    // A panel kept open is in place at the start, without motion.
    _motion.value = _open == null ? 0 : 1;
    HardwareKeyboard.instance.addHandler(_onKeyOverDialog);
    DialogHost.openCount.addListener(_onDialogs);
    DialogHost.addOpeningListener(_onOpening);
    FocusManager.instance.addListener(_onFocus);
    _catcher.addListener(_onCatcherFocus);
    GestureBinding.instance.pointerRouter.addGlobalRoute(_onPointer);
  }

  @override
  void dispose() {
    if (identical(_shown, this)) _shown = null;
    HardwareKeyboard.instance.removeHandler(_onKeyOverDialog);
    DialogHost.openCount.removeListener(_onDialogs);
    DialogHost.removeOpeningListener(_onOpening);
    _curve.dispose();
    _motion.dispose();
    FocusManager.instance.removeListener(_onFocus);
    GestureBinding.instance.pointerRouter.removeGlobalRoute(_onPointer);
    _giveBackTimer?.cancel();
    _router?.routeInformationProvider.removeListener(_onRoute);
    _layer?.close();
    _overDialogLayer?.close();
    // A width still waiting out its save delay is written now, after the frame.
    final pending = _pendingSave;
    _saveTimer?.cancel();
    final keep = _keep;
    if (pending != null && keep != null) {
      final value = SplitPrefs(
        fraction: fractionOf(pending),
        collapsed: _open != pending,
      ).toJson();
      scheduleMicrotask(() => keep(pending, value));
    }
    _scope.dispose();
    _handleFocus.dispose();
    _catcher.dispose();
    super.dispose();
  }

  ShellDock? _dockOf(String? id) =>
      id == null ? null : widget.docks.where((d) => d.id == id).firstOrNull;

  Timer? _saveTimer;
  String? _pendingSave;

  /// The [_keeper] from the last build; a width still waiting out its save
  /// delay when the shell is disposed is written with it.
  void Function(String id, Map<String, Object?> value)? _keep;

  /// Opens the dock [id] and focuses it, closing the one that was open. The
  /// panel gets the keyboard immediately ([_catchTyping]).
  bool open(String id) {
    final dock = _dockOf(id);
    if (dock == null) return false;
    // A dialog is open, so the panel goes over it, even if the panel is beside
    // the page under the dialog's scrim, but not over a question of the panel
    // itself.
    if (DialogHost.openCount.value > 0 && !dialogOfPanel) {
      unawaited(_openOverDialog(dock));
      return true;
    }
    _rememberReturn();
    final before = _open;
    final wasShown = isShown;
    setState(() {
      _open = id;
      _byItself = false;
      _touched = true;
      _shownOnce = true;
      _leaving = null;
    });
    if (before != null && before != id) _saveNow(before);
    _saveNow(id);
    // Over the page (as of the last layout): add the layer immediately, in key
    // order, so that the «☰» drawer that gives way to it closes after it, and
    // the one browser history entry stays.
    if (_overlay) _syncLayer(true);
    if (!wasShown) _moveIn();
    _catchTyping();
    _focusAfterFrame();
    return true;
  }

  /// Closes the open dock; the focus in it goes back to the screen.
  void close() {
    final was = _open;
    if (was == null) return;
    final wasShown = isShown;
    if (_scope.hasFocus || _catcher.hasFocus) _returnFocus();
    _focusWhenIn = false;
    setState(() {
      _open = null;
      _byItself = false;
      _touched = true;
      if (wasShown) _leaving = was;
    });
    // Immediately: the «назад» that closed the panel reaches the layer under it
    // only with the next press.
    _syncLayer(false);
    if (wasShown) _moveOut();
    _saveNow(was);
  }

  /// Whether system animations are off, so the panel is in place immediately.
  bool get _still => MediaQuery.maybeDisableAnimationsOf(context) ?? false;

  void _moveIn() {
    if (_still) {
      _motion.value = 1;
    } else {
      // From where it is: a panel still leaving turns back.
      unawaited(_motion.forward(from: _motion.value == 1 ? 0 : null));
    }
  }

  void _moveOut() {
    if (_still) {
      _motion.value = 0;
    } else {
      unawaited(_motion.reverse());
    }
  }

  void _onMotion(AnimationStatus status) {
    if (!mounted) return;
    switch (status) {
      case AnimationStatus.completed:
        // In place: the page beside it takes the narrower window now, and
        // the focus goes in.
        setState(() {});
        if (_focusWhenIn) {
          _focusWhenIn = false;
          _focusAfterFrame();
        }
      case AnimationStatus.dismissed:
        if (_leaving != null) setState(() => _leaving = null);
      case AnimationStatus.forward || AnimationStatus.reverse:
        break;
    }
  }

  /// Opens the dock [id], or closes it if it is open. [byKey] means its key was
  /// pressed: if the panel is open but not focused, this focuses it.
  void toggle(String id, {bool byKey = false}) {
    // The panel is over a dialog: its button closes it.
    if (_closeOverDialog case final close?) {
      close();
      return;
    }
    // A field that hides what is typed (a password, a token) keeps the
    // keyboard, so nothing typed in it goes to a panel on screen. The panel
    // opens with its button.
    if (byKey && EditorPause.hidesInput(FocusManager.instance.primaryFocus)) {
      return;
    }
    // A page dialog is open: the dock button over the dialog brings the panel
    // over it, even if the panel is beside the page.
    if (DialogHost.openCount.value > 0 && !dialogOfPanel) {
      open(id);
      return;
    }
    if (_open != id || !isShown) {
      open(id);
    } else if (byKey && !_scope.hasFocus) {
      // As from a closed panel: the keys typed right after it are kept
      // until the field of the panel has the focus.
      _rememberReturn();
      _catchTyping();
      _focusAfterFrame();
      WidgetsBinding.instance.scheduleFrame();
    } else {
      close();
    }
  }

  /// The keys that only modify another: they leave the edits kept.
  static final _modifiers = {
    LogicalKeyboardKey.shiftLeft,
    LogicalKeyboardKey.shiftRight,
    LogicalKeyboardKey.controlLeft,
    LogicalKeyboardKey.controlRight,
    LogicalKeyboardKey.altLeft,
    LogicalKeyboardKey.altRight,
    LogicalKeyboardKey.metaLeft,
    LogicalKeyboardKey.metaRight,
  };

  /// The editing keys that the edits handle, without Shift.
  static final _editKeys = {
    LogicalKeyboardKey.backspace: TextEdit.backspace,
    LogicalKeyboardKey.delete: TextEdit.delete,
    LogicalKeyboardKey.arrowLeft: TextEdit.left,
    LogicalKeyboardKey.arrowRight: TextEdit.right,
    LogicalKeyboardKey.home: TextEdit.home,
    LogicalKeyboardKey.end: TextEdit.end,
  };

  /// Handles an action key ([DockKey]) of the dock [id] pressed in the shell:
  /// the panel opens as with its key (or, if already open, takes the keyboard,
  /// and what is typed meanwhile goes into it), and the action runs. Never
  /// closes the panel. A field that hides what is typed keeps the key.
  void runKey(String id, DockKey key) {
    final dock = _dockOf(id);
    if (dock == null) return;
    if (EditorPause.hidesInput(FocusManager.instance.primaryFocus)) return;
    final overDialog = DialogHost.openCount.value > 0 && !dialogOfPanel;
    if (_closeOverDialog != null) {
      // The panel over a dialog is there: the action only.
    } else if (overDialog || _open != id || !isShown) {
      open(id);
    } else if (!_scope.hasFocus) {
      _rememberReturn();
      _catchTyping();
      _focusAfterFrame();
      WidgetsBinding.instance.scheduleFrame();
    }
    key.run(ref);
  }

  /// Returns what was typed for the panel and not given to a text field.
  String takeTyped() {
    final text = _typed.toString();
    _typed.clear();
    return text;
  }

  NavigatorState? _navigator;

  /// The «назад» layer of a panel over the page ([BackLayers]). A press of
  /// «назад» (the system one in a build with its own window, or the browser's
  /// over the history entry that the layers keep) closes it as one of the
  /// layers over the page, by the order they opened: a dialog over the panel
  /// goes first, the «☰» drawer under it after. The panel keeps no separate
  /// browser history entry: [PageBackKeys] keeps one for all the layers. `null`
  /// if the panel is beside the page or closed.
  BackLayer? _layer;

  /// The layer of the panel over a dialog, while it is open: that panel's
  /// route, which is a layer in a browser at any width (`showAppDialog`). The
  /// layers of its content ([ShellDockArea.openLayer]) are inside it.
  BackLayer? _overDialogLayer;

  /// The layers the content of the panel laid over itself
  /// ([ShellDockArea.openLayer]), in the order they opened.
  final _inner = <DockLayer>[];

  GoRouter? _router;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final router = GoRouter.maybeOf(context);
    if (router == _router) return;
    _router?.routeInformationProvider.removeListener(_onRoute);
    _router = router?..routeInformationProvider.addListener(_onRoute);
  }

  // The listeners stay in the class: two tear-offs of a method of an extension
  // are not equal, so `removeListener` would not find the one that was added.

  void _onFocus() {
    final focus = FocusManager.instance.primaryFocus;
    if (focus == null) return;
    if (_inPanel(focus)) {
      // The user is working in it, so from now on it is a panel they opened.
      if (_byItself) {
        _byItself = false;
        _touched = true;
        _shownOnce = true;
      }
      // Left by a click: the editor has already handled the loss of focus, so
      // the way back is the one it offers now.
      final last = _lastPage;
      if (_comeBack == null && last != null) {
        if (_mounted(last)) {
          _comeBack = EditorPause.pause(last);
        } else {
          // The page it was on is gone (another address, a screen opened
          // over it and closed): there is no way back to it.
          _lastPage = null;
        }
      }
      return;
    }
    // While the catcher holds the keyboard, focus that the program moves into
    // the page does not show where the user is working ([_onCatcherFocus]).
    if (!_holding && _inPage(focus)) {
      _lastPage = focus;
      final paused = _comeBack;
      _comeBack = null;
      // The user went to the page on their own, not through the panel.
      paused?.giveUp?.call();
    }
  }

  void _onPointer(PointerEvent event) {
    if (event is PointerDownEvent) _personActed = true;
  }

  /// The catcher gave the keyboard away. If it went to the panel, the typed
  /// text goes into its field; if the program moved it to the page (an editor
  /// that starts after its frame, a page that focuses itself), the catcher
  /// takes it back; if the user moved it (Esc, a click, Tab), the typed text is
  /// dropped.
  void _onCatcherFocus() {
    if (_catcher.hasFocus) return;
    // For a panel over a dialog: its own holder takes what is typed.
    if (_overCatching) return;
    final focus = FocusManager.instance.primaryFocus;
    if (focus != null && _inPanel(focus)) {
      _holding = false;
      // After the field has taken the focus (and selected what it selects).
      if (_typed.isNotEmpty) scheduleMicrotask(() => _giveTyped(focus));
      return;
    }
    if (_holding && !_personActed && _reclaims < 3 && mounted) {
      _reclaims++;
      // Not inside the focus manager's notification.
      scheduleMicrotask(() {
        if (!mounted || !_holding || _personActed) return;
        _catcher.requestFocus();
        // The panel's field gets it after the next frame, unless a hold over
        // the panel's own «назад» is pending: its release gives the keyboard
        // back.
        if (_giveBackTo == null) _focusAfterFrame();
        WidgetsBinding.instance.scheduleFrame();
      });
      return;
    }
    _holding = false;
    _typed.clear();
  }

  /// Handles a dock key while a dialog is open. The shell's keys do not reach
  /// the focus in a dialog, so this keyboard handler takes the key: it opens
  /// the panel over the dialog and, when pressed in a panel over a dialog,
  /// closes it. As in the shell, a field that hides what is typed keeps the
  /// key; the same goes for a dock already on screen (under the dialog).
  bool _onKeyOverDialog(KeyEvent event) {
    if (!mounted) return false;
    // A panel over a dialog is going away: its characters are kept for the
    // field of the dialog.
    if (_overLeaving) {
      if (_collectBack(event)) return true;
      // A key that the edits do not handle (Tab, Enter, F-keys, with Ctrl or
      // Alt, Shift with an arrow): apply what was kept now, let the key then do
      // what it does in the field, and keep on from there, so that the
      // characters after it are kept too.
      if (event is KeyDownEvent &&
          !ShellDockAreaState._modifiers.contains(event.logicalKey)) {
        _applyLeaving();
        _leaveRebase = true;
      }
    }
    if (event is! KeyDownEvent || DialogHost.openCount.value == 0) {
      return false;
    }
    final keys = HardwareKeyboard.instance;
    final dock = widget.docks
        .where((d) => d.activator.accepts(event, keys))
        .firstOrNull;
    if (dock == null) return _onDockKeyOverDialog(event);
    final focus = FocusManager.instance.primaryFocus;
    // The focus is in the shell: the shell's own keys handle it.
    if (focus?.context?.findAncestorStateOfType<ShellDockAreaState>() == this) {
      return false;
    }
    if (_closeOverDialog case final close?) {
      close();
      return true;
    }
    if (EditorPause.hidesInput(focus) || dialogOfPanel) return false;
    unawaited(_openOverDialog(dock));
    return true;
  }

  /// The router reported a new address while the keyboard is held for the panel
  /// ([_holdForPanel]): this is the news of the layers' own «назад», so the
  /// panel field gets the keyboard back.
  void _onRoute() {
    if (_giveBackTo != null) _releaseHold();
  }

  /// Rebuilds after [change]; the parts of the state call it ([setState] is for
  /// the class itself).
  void _update(VoidCallback change) => setState(change);

  @override
  Widget build(BuildContext context) {
    ref.listen(layoutPrefsProvider, _onPrefs);
    for (final d in widget.docks) {
      if (d.start case final start?) ref.listen<DockStart?>(start, _onStart);
    }
    _keep = _keeper();
    final compact = CompactWindow.of(context);
    return LayoutBuilder(
      builder: (context, constraints) {
        final area = constraints.maxWidth;
        _area = area;
        final overlay =
            compact ||
            area <
                ShellDockArea.minWidth +
                    ShellDockArea.minMain +
                    ShellDockArea.handleWidth;
        _overlay = overlay;
        final dock = _dockOf(_open);
        _noRoom =
            _byItself && _lacksRoom(MediaQuery.sizeOf(context).width, overlay);
        final shown =
            dock != null && (_byItself ? !_noRoom : !overlay || _shownOnce);
        if (shown && !_byItself) _shownOnce = true;
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (!mounted) return;
          _syncLayer(shown && overlay);
        });
        // The panel on the screen: the open one, or the one going back to
        // the edge.
        final drawn = shown ? dock : _dockOf(_leaving);
        final width = drawn == null
            ? 0.0
            : overlay
            ? math.min(area, ShellDockArea.overlayWidth)
            : _sideWidth(drawn.id, area) + ShellDockArea.handleWidth;
        // The menu and the page beside the panel lay out for the window without
        // the panel: they choose their layout by the window width
        // (`DsBreakpoint`, `MediaQuery.sizeOf`), and the panel takes part of
        // it. The page is laid out once, as the motion starts: it makes room
        // while the eye follows the panel moving in; on the way back, it takes
        // the whole window immediately and the panel leaves over it (laying the
        // page out after the panel came to rest would be a separate jump). With
        // the panel closed or over the page, they get the window as it is.
        final window = MediaQuery.of(context);
        final inPlace = _motion.status == AnimationStatus.completed;
        final beside = shown && !overlay;
        // While sliding in, the panel takes no focus yet; while sliding out, it
        // takes neither focus nor pointer input.
        final reachable = shown && inPlace;
        return Stack(
          children: [
            Positioned(
              left: 0,
              top: 0,
              bottom: 0,
              right: beside ? width : 0,
              child: MediaQuery(
                data: beside
                    ? window.copyWith(
                        size: Size(
                          math.max(0, window.size.width - width),
                          window.size.height,
                        ),
                      )
                    : window,
                child: _UnderDock(under: shown && overlay, child: widget.child),
              ),
            ),
            // Holds the keyboard between the dock key and the panel's first
            // focus; it is invisible.
            Positioned(
              left: 0,
              top: 0,
              width: 0,
              height: 0,
              child: Focus(
                focusNode: _catcher,
                onKeyEvent: _onCaughtKey,
                includeSemantics: false,
                child: const SizedBox.shrink(),
              ),
            ),
            if (drawn != null && overlay) _scrim(shown),
            if (drawn != null)
              Positioned(
                key: const ValueKey('shell-dock'),
                top: 0,
                bottom: 0,
                right: 0,
                width: width,
                child: _moving(
                  _panel(drawn, overlay, covers: overlay && width >= area),
                  shown: shown,
                  reachable: reachable,
                ),
              ),
          ],
        );
      },
    );
  }

  /// Darkens the page under a panel that lies over it; a press closes the panel.
  Widget _scrim(bool shown) => Positioned.fill(
    child: IgnorePointer(
      ignoring: !shown,
      child: AnimatedBuilder(
        animation: _curve,
        builder: (context, _) => ModalBarrier(
          key: const Key('shell-dock-scrim'),
          color: Theme.of(context).colorScheme.scrim
              .withValues(alpha: 0.32 * _curve.value.clamp(0.0, 1.0)),
          onDismiss: close,
          semanticsLabel: 'Закрити панель',
        ),
      ),
    ),
  );

  /// [panel] as it slides in and out: it takes the pointer while it is [shown]
  /// and the keyboard once it is [reachable].
  Widget _moving(
    Widget panel, {
    required bool shown,
    required bool reachable,
  }) => ClipRect(
    child: SlideTransition(
      position: _slide,
      child: IgnorePointer(
        ignoring: !shown,
        child: ExcludeFocus(excluding: !reachable, child: panel),
      ),
    ),
  );

  Widget _panel(ShellDock dock, bool overlay, {required bool covers}) {
    final scheme = Theme.of(context).colorScheme;
    final elevation = overlay ? DsShape.of(context).elevationCard : 0.0;
    return FocusScope(
      node: _scope,
      onKeyEvent: _onKey,
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (!overlay) _edge(),
          Expanded(
            child: Material(
              key: ValueKey('shell-dock-${dock.id}'),
              color: scheme.surface,
              elevation: elevation,
              child: TabOrder.group(
                Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    TabOrder.part(
                      1,
                      _DockHeader(dock: dock, back: covers, onClose: close),
                    ),
                    Expanded(
                      child: TabOrder.part(
                        0,
                        _PanelContent(
                          area: this,
                          child: Builder(builder: dock.build),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// A panel header, as tall as the top bar: the mark that the module provides
/// ([ShellDock.mark]) and the panel name; «Закрити панель» at the end, or «←»
/// at the start when the panel covers the window (a phone), as on a dialog page
/// there. Both close the panel, are named «Закрити панель» and use the key
/// `shell-dock-close-<id>`.
class _DockHeader extends StatelessWidget {
  const _DockHeader({
    required this.dock,
    required this.back,
    required this.onClose,
  });

  final ShellDock dock;
  final bool back;
  final VoidCallback onClose;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final mark = dock.mark;
    final close = ToolbarIconButton(
      key: Key('shell-dock-close-${dock.id}'),
      // On a phone «←» also closes the panel, and its label says so, because
      // the content may have its own «←» under it.
      tooltip: AppCommands.withKey(context, 'Закрити панель', dock.activator),
      icon: back ? Icons.arrow_back : Icons.close,
      onPressed: onClose,
    );
    return Container(
      height: 48,
      padding: EdgeInsets.only(
        left: back ? DsSpace.xs : DsSpace.lg,
        right: DsSpace.xs,
      ),
      decoration: BoxDecoration(
        color: DsColors.of(context).topBarBackground,
        border: Border(bottom: BorderSide(color: scheme.outlineVariant)),
      ),
      child: Row(
        children: [
          if (back) ...[close, const SizedBox(width: DsSpace.xs)],
          if (mark != null) ...[
            SizedBox.square(
              key: Key('shell-dock-mark-${dock.id}'),
              dimension: ShellMark.headerSize,
              child: mark.build(context, ShellMark.headerSize),
            ),
            const SizedBox(width: DsSpace.md),
          ],
          Expanded(
            child: Text(
              dock.label,
              style: DsText.title(context),
              overflow: TextOverflow.ellipsis,
            ),
          ),
          if (!back) close,
        ],
      ),
    );
  }
}

/// A panel over a dialog ([ShellDockAreaState._openOverDialog]): at the right
/// edge of the window, as wide as a panel over the page (the whole window of a
/// phone), with the same header and content as the panel in the shell. It
/// slides in as the shell panel does, from the right edge with
/// [DsMotion.dockCurve] over [DsDuration.dockOpen] (the dialog route runs that
/// long, `showAppDialog(motion:)`). Until it is in place, its holder takes what
/// is typed ([onKey]); then the first field of its content in Tab order gets
/// the focus and that text ([giveTyped]). Esc and the dock key (handled by the
/// area) close it.
class _DockOverDialog extends StatefulWidget {
  const _DockOverDialog({
    required this.dock,
    required this.onClose,
    required this.onKey,
    required this.onHeld,
    required this.giveTyped,
  });

  final ShellDock dock;
  final VoidCallback onClose;
  final FocusOnKeyEventCallback onKey;

  /// The holder has the keyboard: the catcher of the shell lets it go.
  final VoidCallback onHeld;

  /// Puts what was typed into the field that took the focus.
  final void Function(FocusNode field) giveTyped;

  @override
  State<_DockOverDialog> createState() => _DockOverDialogState();
}

class _DockOverDialogState extends State<_DockOverDialog> {
  final _scope = FocusScopeNode(debugLabel: 'ShellDock over a dialog');

  /// Holds the keyboard while the panel comes in.
  final _hold = FocusNode(
    debugLabel: 'ShellDock over a dialog: typed ahead',
    skipTraversal: true,
  );

  Animation<double>? _route;
  Animation<Offset>? _slide;

  @override
  void initState() {
    super.initState();
    _hold.addListener(() {
      if (_hold.hasFocus) widget.onHeld();
    });
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_route != null) return;
    final route = ModalRoute.of(context)?.animation;
    _route = route;
    if (route != null) {
      _slide = CurvedAnimation(
        parent: route,
        curve: DsMotion.dockCurve,
        reverseCurve: DsMotion.dockReverseCurve,
      ).drive(Tween(begin: const Offset(1, 0), end: Offset.zero));
    }
    // The keyboard is the panel's from its first frame.
    _hold.requestFocus();
    if (route == null || route.isCompleted) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _focusFirst());
    } else {
      void done(AnimationStatus status) {
        if (status != AnimationStatus.completed) return;
        route.removeStatusListener(done);
        _focusFirst();
      }

      route.addStatusListener(done);
    }
  }

  @override
  void dispose() {
    _hold.dispose();
    _scope.dispose();
    super.dispose();
  }

  void _focusFirst() {
    if (!mounted) return;
    // The user went elsewhere meanwhile (a click, Tab).
    if (_scope.hasFocus && !_hold.hasPrimaryFocus) return;
    final first = OrderedTraversalPolicy().findFirstFocus(
      _scope,
      ignoreCurrentFocus: true,
    );
    final target = first ?? _scope;
    target.requestFocus();
    // After the field has taken the focus (and selected what it selects).
    scheduleMicrotask(() {
      if (mounted && target.hasPrimaryFocus) widget.giveTyped(target);
    });
  }

  @override
  Widget build(BuildContext context) {
    final window = MediaQuery.sizeOf(context);
    final width = math.min(window.width, ShellDockArea.overlayWidth);
    Widget panel = Material(
      key: ValueKey('shell-dock-over-dialog-${widget.dock.id}'),
      color: Theme.of(context).colorScheme.surface,
      elevation: DsShape.of(context).elevationCard,
      child: TabOrder.group(
        Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            TabOrder.part(
              1,
              _DockHeader(
                dock: widget.dock,
                back: width >= window.width,
                onClose: widget.onClose,
              ),
            ),
            Expanded(
              child: TabOrder.part(0, Builder(builder: widget.dock.build)),
            ),
          ],
        ),
      ),
    );
    final slide = _slide;
    if (slide != null) panel = SlideTransition(position: slide, child: panel);
    return Align(
      alignment: Alignment.centerRight,
      child: SizedBox(
        width: width,
        child: CallbackShortcuts(
          bindings: {AppCommands.back: widget.onClose},
          child: FocusScope(
            node: _scope,
            child: Stack(
              fit: StackFit.expand,
              children: [
                panel,
                Positioned(
                  left: 0,
                  top: 0,
                  width: 0,
                  height: 0,
                  child: Focus(
                    focusNode: _hold,
                    onKeyEvent: widget.onKey,
                    includeSemantics: false,
                    child: const SizedBox.shrink(),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// The panel content in the shell: a dialog opened from inside it belongs to
/// the panel ([ShellDockAreaState._onOpening]).
class _PanelContent extends StatelessWidget {
  const _PanelContent({required this.area, required this.child});

  final ShellDockAreaState area;
  final Widget child;

  @override
  Widget build(BuildContext context) => child;
}

/// An editing key kept while a panel over a dialog is closing.
enum TextEdit { backspace, delete, left, right, home, end }

/// [text] with [edits] applied at its end: a character is appended, Backspace
/// removes the last one; the other keys do nothing here (a field with no text
/// to edit).
String applyTyped(String text, List<Object> edits) {
  var out = text;
  for (final e in edits) {
    if (e is String) {
      out += e;
    } else if (e == TextEdit.backspace && out.isNotEmpty) {
      out = out.substring(0, out.length - 1);
    }
  }
  return out;
}

/// The dialog field after the panel over it has closed. [kept] is the field
/// when the keys began, [now] its text now, and [edits] the keys in order:
/// characters or editing keys ([TextEdit]). The field took some of the last
/// characters itself, at its caret and in order (a browser), or none (the
/// Ctrl+K search), and no editing keys, so [now] is [kept] with its selection
/// replaced by some of the typed characters. The result is [kept] with every
/// key applied as in the field itself: a character replaces the selection,
/// Backspace and Delete remove the character before or after the caret (or the
/// selection), and ← → Home End move the caret. `null` means the field changed
/// some other way (a click, a paste): it stays as it is.
@visibleForTesting
TextEditingValue? afterLeaving({
  required TextEditingValue kept,
  required String now,
  required List<Object> edits,
}) {
  final was = kept.text;
  final sel = kept.selection.isValid
      ? kept.selection
      : TextSelection.collapsed(offset: was.length);
  final start = math.min(sel.start, was.length);
  final end = math.min(sel.end, was.length);
  if (now != was) {
    final head = was.substring(0, start);
    final tail = was.substring(end);
    if (now.length < head.length + tail.length ||
        !now.startsWith(head) ||
        !now.endsWith(tail)) {
      return null;
    }
    final took = now.substring(head.length, now.length - tail.length);
    final typed = edits.whereType<String>().join();
    if (!typed.endsWith(took)) return null;
  }
  if (edits.isEmpty) return kept;
  // The keys on the field as it was.
  var text = was;
  var at = start;
  var to = end;
  for (final e in edits) {
    if (e is String) {
      text = text.replaceRange(at, to, e);
      at += e.length;
    } else {
      switch (e as TextEdit) {
        case TextEdit.backspace:
          if (to > at) {
            text = text.replaceRange(at, to, '');
          } else if (at > 0) {
            text = text.replaceRange(at - 1, at, '');
            at -= 1;
          }
        case TextEdit.delete:
          if (to > at) {
            text = text.replaceRange(at, to, '');
          } else if (at < text.length) {
            text = text.replaceRange(at, at + 1, '');
          }
        case TextEdit.left:
          at = to > at ? at : math.max(0, at - 1);
        case TextEdit.right:
          at = to > at ? to : math.min(text.length, at + 1);
        case TextEdit.home:
          at = 0;
        case TextEdit.end:
          at = text.length;
      }
    }
    to = at;
  }
  return TextEditingValue(
    text: text,
    selection: TextSelection.collapsed(offset: at),
  );
}

/// Tells the page whether a panel covers it ([ShellDockArea.isOverPage]).
class _UnderDock extends InheritedWidget {
  const _UnderDock({required this.under, required super.child});

  final bool under;

  @override
  bool updateShouldNotify(_UnderDock old) => old.under != under;
}
