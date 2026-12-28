import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:oblik/core/ui/help_topic/help_topic.dart';

import '../../../harness_core/harness.dart';

/// `HelpTopicScope`: the topic of the screen under it, as «?» / F1 read it.
class HelpTopicScopeHarness extends Harness {
  HelpTopicScopeHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<HelpTopicScopeHarness>(
    'тема довідки екрана',
    _isScope,
    HelpTopicScopeHarness.new,
  );

  static bool _isScope(Widget w) => w is HelpTopicScope;

  /// The topic that is open now, from the innermost scope.
  HelpTopic? get openTopic => ProviderScope.containerOf(
    element,
    listen: false,
  ).read(contextHelpProvider);
}

/// `HelpTopicButton`: «Можливості» of a form or a page.
class HelpTopicButtonHarness extends Harness {
  HelpTopicButtonHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<HelpTopicButtonHarness>(
    'кнопка довідки',
    _isButton,
    HelpTopicButtonHarness.new,
  );

  static bool _isButton(Widget w) => w is HelpTopicButton;

  /// Opens the help.
  Future<void> open() => tap();
}
