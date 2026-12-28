// Tests the help topic of a screen: `HelpTopicScope` publishes it for «?» / F1
// while the screen is open, and `HelpTopicButton` opens the address that the
// help of the program gives (`helpLocatorProvider`), or the unresolved one.
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_riverpod/misc.dart' show Override;
import 'package:flutter_test/flutter_test.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/theme/app_theme.dart';
import 'package:oblik/core/ui/help_topic/help_topic.dart';

import '../../../harness_core/harness.dart';
import 'help_topic_harness.dart';

const _topic = PageHelpTopic('07-retail', anchor: 'import');

Future<ScreenHarness> _pump(
  WidgetTester tester, {
  bool compact = false,
  List<Override> overrides = const [],
}) async {
  final router = GoRouter(
    routes: [
      GoRoute(
        path: '/',
        builder: (_, _) => Scaffold(
          body: HelpTopicScope(
            topic: _topic,
            child: HelpTopicButton(topic: _topic, compact: compact),
          ),
        ),
      ),
      GoRoute(
        path: '/help/:page',
        builder: (_, state) => Scaffold(
          body: HelpTopicScope(
            topic: null,
            child: Text(Uri.decodeFull('${state.uri}')),
          ),
        ),
      ),
    ],
  );
  addTearDown(router.dispose);
  await tester.pumpWidget(
    ProviderScope(
      overrides: overrides,
      child: MaterialApp.router(theme: AppTheme.of(), routerConfig: router),
    ),
  );
  await tester.pumpAndSettle();
  return ScreenHarness(tester);
}

void main() {
  testWidgets('the scope publishes the topic while its screen is open', (
    tester,
  ) async {
    final screen = await _pump(tester);
    expect(screen.first(HelpTopicScopeHarness.kind).openTopic, same(_topic));
    await screen.first(HelpTopicButtonHarness.kind).open();
    expect(screen.first(HelpTopicScopeHarness.kind).openTopic, isNull);
  });

  testWidgets('the button opens the address of the help of the program', (
    tester,
  ) async {
    final screen = await _pump(
      tester,
      compact: true,
      overrides: [
        helpLocatorProvider.overrideWithValue(
          (topic, {section}) => '/help/found',
        ),
      ],
    );
    await screen.first(HelpTopicButtonHarness.kind).open();
    expect(screen.hasText('/help/found'), isTrue);
  });

  testWidgets('without the help the address keeps the page and the anchor', (
    tester,
  ) async {
    final screen = await _pump(tester);
    await screen.first(HelpTopicButtonHarness.kind).open();
    final address = Uri.parse(screen.texts.single);
    expect(address.path, '/help/07-retail');
    expect('$address', contains('import'));
  });
}
