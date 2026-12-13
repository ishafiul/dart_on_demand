import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'package:flutter_web/main.dart';

void main() {
  testWidgets('the counter counts', (tester) async {
    await tester.pumpWidget(const App());
    expect(find.text('Clicked 0 times'), findsOneWidget);
    await tester.tap(find.text('Click'));
    await tester.pump();
    expect(find.text('Clicked 1 times'), findsOneWidget);
  });

  testWidgets('paths open their pages', (tester) async {
    await tester.pumpWidget(MaterialApp(home: page('/hello/Ada%20Lovelace')));
    expect(find.text('Hello, Ada Lovelace!'), findsOneWidget);
    await tester.pumpWidget(MaterialApp(home: page('/nope')));
    expect(find.text('No page at /nope'), findsOneWidget);
  });
}
