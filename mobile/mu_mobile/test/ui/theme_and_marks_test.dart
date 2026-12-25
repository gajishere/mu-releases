import 'package:flutter_test/flutter_test.dart';
import 'package:mu_mobile/ui/material.dart';
import 'package:mu_mobile/ui/theme.dart';
import 'package:mu_mobile/ui/widgets/entry_rows.dart';
import 'package:mu_mobile/ui/widgets/provider_mark.dart';

import 'support/harness.dart';

void main() {
  test('svgPath follows absolute, relative and arc commands', () {
    expect(svgPath('M1 2h3v4H1z').getBounds(), const Rect.fromLTRB(1, 2, 4, 6));
    final circle = svgPath('M12 2a10 10 0 0 1 0 20 10 10 0 0 1 0-20z').getBounds();
    expect(circle.left, closeTo(2, 0.1));
    expect(circle.right, closeTo(22, 0.1));
  });

  testWidgets('switching to light repaints everything on screen, and the choice is saved', (t) async {
    addTearDown(() => MuColors.use(Brightness.dark));
    final rig = Rig();
    await pumpApp(t, rig);
    await rig.connect(t, fixture('snapshot_running'));
    Color? rowText() => t
        .widgetList<RichText>(find.descendant(of: find.byType(EntryRow).last, matching: find.byType(RichText)))
        .first
        .text
        .style
        ?.color;
    final dark = rowText();
    await rig.core.setAppearance(Brightness.light);
    await settle(t);
    expect(MuColors.isLight, isTrue);
    expect(rowText(), isNot(dark));
    expect(t.widget<Scaffold>(find.byType(Scaffold).last).backgroundColor, MuColors.bg0);
    expect(await rig.core.tickets.loadText('mu_appearance'), 'light');
    // "System" follows the phone again.
    await rig.core.setAppearance(null);
    await settle(t);
    expect(MuColors.isLight, isFalse);
    expect(rowText(), dark);
    expectNoException(t);
    await rig.shutdown(t);
  });
}
