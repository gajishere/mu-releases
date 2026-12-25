/// Design tokens for the phone remote. They follow the desktop (`palette.rs`, `primitives.rs`): near-black (or
/// warm paper) base, hairline borders, one ink, and colour only where it means something.
///
/// Colour rule: ink ([MuColors.primary]) = the primary action (Send, Approve, confirm). [MuColors.signal] = "needs
/// you" or "live" (streaming caret, running dot, attention badges); like the desktop's Monochrome accent it is ink
/// too, so state is always also said in words. Amber [MuColors.warn] = queued / waiting / offline / approaching a
/// limit. Rose [MuColors.danger] (always with an icon) = failed / dangerous / over a limit.
///
/// Surface rule: a card is `bg0` with a `lineStrong` border and a `bg1` header band ([MuCard]); badges have a soft
/// fill and no border; rows inside a card are split by a hairline, never by nested bordered cards.
library;


import 'material.dart';
import 'motion.dart';

class _Palette {
  const _Palette({
    required this.bg0,
    required this.bg1,
    required this.bg2,
    required this.bg3,
    required this.line,
    required this.lineStrong,
    required this.ink1,
    required this.ink2,
    required this.ink3,
    required this.signal,
    required this.signalSoft,
    required this.onSignal,
    required this.ok,
    required this.warn,
    required this.warnLine,
    required this.danger,
    required this.dangerSoft,
    required this.dangerLine,
    required this.link,
    required this.think,
    required this.ask,
    required this.claude,
    required this.openai,
    required this.gemini,
    required this.added,
    required this.addedSoft,
  });
  final Color bg0, bg1, bg2, bg3, line, lineStrong, ink1, ink2, ink3, signal, signalSoft, onSignal, ok, warn, warnLine, danger, dangerSoft, dangerLine, link, think, ask, claude, openai, gemini, added, addedSoft;
}

/// The desktop's Obsidian Charcoal theme with its white (Monochrome) accent, value for value (`palette.rs`).
const _dark = _Palette(
  bg0: Color(0xFF09090B),
  bg1: Color(0xFF111115),
  bg2: Color(0xFF18181D),
  bg3: Color(0xFF212128),
  line: Color(0xFF24242B),
  lineStrong: Color(0xFF363640),
  ink1: Color(0xFFF3F2EE),
  ink2: Color(0xFFBDBAB3),
  ink3: Color(0xFF939089),
  signal: Color(0xFFF3F2EE),
  signalSoft: Color(0x24F3F2EE),
  onSignal: Color(0xFF161618),
  ok: Color(0xFF8CE990),
  warn: Color(0xFFFBBF24),
  warnLine: Color(0x44FBBF24),
  danger: Color(0xFFFF7D99),
  dangerSoft: Color(0x22F75275),
  dangerLine: Color(0x66F75275),
  link: Color(0xFF7DC4E4),
  think: Color(0xFFC099FF),
  ask: Color(0xFFE5C07B),
  claude: Color(0xFFD97757),
  openai: Color(0xFFD4D4D8),
  gemini: Color(0xFF7AA7FF),
  added: Color(0xFF8CE990),
  addedSoft: Color(0x187EE081),
);

/// The desktop's Paper Light theme.
const _light = _Palette(
  bg0: Color(0xFFF8F7F4),
  bg1: Color(0xFFF0EEE9),
  bg2: Color(0xFFE7E4DD),
  bg3: Color(0xFFDCD8CF),
  line: Color(0xFFDAD6CD),
  lineStrong: Color(0xFFC2BDB2),
  ink1: Color(0xFF161618),
  ink2: Color(0xFF464549),
  ink3: Color(0xFF5C5B61),
  signal: Color(0xFF18181B),
  signalSoft: Color(0x1C18181B),
  onSignal: Color(0xFFFFFFFF),
  ok: Color(0xFF166534),
  warn: Color(0xFF7F3B0C),
  warnLine: Color(0x557F3B0C),
  danger: Color(0xFF9F1239),
  dangerSoft: Color(0x1AE11D48),
  dangerLine: Color(0x66E11D48),
  link: Color(0xFF0369A1),
  think: Color(0xFF6D28D9),
  ask: Color(0xFF8A5200),
  claude: Color(0xFFC25D3B),
  openai: Color(0xFF27272A),
  gemini: Color(0xFF2563EB),
  added: Color(0xFF166534),
  addedSoft: Color(0x1C16A34A),
);

/// Colour tokens (same family as the desktop `palette.rs`), read from the palette in use. They are getters, not
/// constants: [MuColors.use] switches light and dark at run time and `app.dart` repaints the whole tree.
abstract final class MuColors {
  static _Palette _p = _dark;
  static bool get isLight => identical(_p, _light);

  /// Returns whether the palette changed.
  static bool use(Brightness b) {
    final next = b == Brightness.light ? _light : _dark;
    final changed = !identical(next, _p);
    _p = next;
    return changed;
  }

  static Color get bg0 => _p.bg0;
  static Color get bg1 => _p.bg1;
  static Color get bg2 => _p.bg2;
  static Color get bg3 => _p.bg3;
  static Color get line => _p.line;
  static Color get lineStrong => _p.lineStrong;
  static Color get ink1 => _p.ink1;
  static Color get ink2 => _p.ink2;
  static Color get ink3 => _p.ink3;
  static Color get signal => _p.signal;
  static Color get signalSoft => _p.signalSoft;
  static Color get onSignal => _p.onSignal;
  static Color get ok => _p.ok;
  static Color get warn => _p.warn;
  static Color get warnLine => _p.warnLine;
  static Color get danger => _p.danger;
  static Color get dangerSoft => _p.dangerSoft;
  static Color get dangerLine => _p.dangerLine;
  static Color get link => _p.link;

  /// Timeline: the model working, and waiting for an answer.
  static Color get think => _p.think;
  static Color get ask => _p.ask;
  static Color get claude => _p.claude;
  static Color get openai => _p.openai;
  static Color get gemini => _p.gemini;
  static Color get added => _p.added;
  static Color get addedSoft => _p.addedSoft;

  /// Primary action: ink fill, base text.
  static Color get primary => ink1;
  static Color get onPrimary => bg0;
  static Color get onDanger => isLight ? const Color(0xFFFFFFFF) : bg0;

  /// Press feedback and progress wash over any surface.
  static Color get press => ink1.withValues(alpha: 0.08);
}

/// 4/8 spacing scale.
abstract final class MuSpace {
  static const double x1 = 4;
  static const double x2 = 8;
  static const double x3 = 12;
  static const double x4 = 16;
  static const double x5 = 20;
  static const double x6 = 24;
  static const double x8 = 32;
}

abstract final class MuRadius {
  static const double sm = 8;
  static const double md = 10;
  static const double lg = 14;

  /// Menus, the message box, and the top of a sheet.
  static const double xl = 22;
  static const double sheet = 28;
  static BorderRadius get rSm => BorderRadius.circular(sm);
  static BorderRadius get rMd => BorderRadius.circular(md);
  static BorderRadius get rLg => BorderRadius.circular(lg);
}

abstract final class MuMotion {
  static const Duration fast = Duration(milliseconds: 120);
  static const Duration base = Duration(milliseconds: 200);
  static const Duration slow = Duration(milliseconds: 320);

  /// Pages and tabs: see `motion.dart`.
  static const Duration page = Duration(milliseconds: 140);

  static const Curve out = Curves.easeOutCubic;

  /// Zero when the system "reduce motion" / "remove animations" setting is on.
  static Duration d(BuildContext context, Duration normal) =>
      MediaQuery.maybeDisableAnimationsOf(context) == true ? Duration.zero : normal;
}

/// Type scale: six named roles (display 28, title 20, body 15, label 13 w500, caption 12, mono 13).
/// Every role names the bundled family (themes that replace the default style would otherwise fall back to the phone's
/// own font) and its letterSpacing (Material's wide default looks like another font).
abstract final class MuText {
  static const String ui = 'Inter';

  static TextStyle get display => TextStyle(
    fontFamily: ui,
    fontSize: 28,
    height: 1.15,
    fontWeight: FontWeight.w500,
    letterSpacing: -0.3,
    color: MuColors.ink1,
  );
  static TextStyle get title => TextStyle(
    fontFamily: ui,
    fontSize: 20,
    height: 1.25,
    fontWeight: FontWeight.w600,
    letterSpacing: 0,
    color: MuColors.ink1,
  );
  static TextStyle get body => TextStyle(fontFamily: ui, fontSize: 15, height: 1.5, letterSpacing: 0, color: MuColors.ink1);
  static TextStyle get label => TextStyle(
    fontFamily: ui,
    fontSize: 13,
    height: 1.3,
    letterSpacing: 0,
    fontWeight: FontWeight.w500,
    color: MuColors.ink1,
  );
  static TextStyle get caption => TextStyle(fontFamily: ui, fontSize: 12, height: 1.35, letterSpacing: 0, color: MuColors.ink3);
  static TextStyle get mono => TextStyle(
    fontSize: 13,
    height: 1.45,
    letterSpacing: 0,
    color: MuColors.ink1,
    fontFamily: 'JetBrains Mono', // bundled, like the desktop
    fontFamilyFallback: const ['monospace'],
  );

  // Derived (no new sizes).
  /// Body size, medium: card titles, row titles.
  static TextStyle get headline => TextStyle(
    fontFamily: ui,
    fontSize: 15,
    height: 1.3,
    fontWeight: FontWeight.w600,
    letterSpacing: 0,
    color: MuColors.ink1,
  );
  static TextStyle get bodySmall => TextStyle(fontFamily: ui, fontSize: 13, height: 1.45, letterSpacing: 0, color: MuColors.ink2);

  /// Section label (rendered upper-case by [SectionLabel]).
  static TextStyle get overline => TextStyle(
    fontFamily: ui,
    fontSize: 11.5,
    height: 1.2,
    fontWeight: FontWeight.w500,
    letterSpacing: 0.4,
    color: MuColors.ink3,
  );
  static TextStyle get tabular => TextStyle(
    fontFamily: ui,
    fontSize: 12,
    height: 1.3,
    letterSpacing: 0,
    color: MuColors.ink3,
    fontFeatures: const [FontFeature.tabularFigures()],
  );
}

enum MuLevel { base, raised, floating }

/// Foreground outline for a card whose content has its own fill: that fill would cover the border at the corners.
BoxDecoration muEdge({double radius = MuRadius.md, Color? border}) => BoxDecoration(
      borderRadius: BorderRadius.circular(radius),
      border: Border.all(color: border ?? MuColors.lineStrong),
    );

/// Layered surface decoration (base / raised / floating). `floating` is reserved for decision cards
/// (approval, question); it carries a soft shadow on dark.
BoxDecoration muSurface(
  MuLevel level, {
  double radius = MuRadius.md,
  Color? border,
  Color? fill,
}) {
  switch (level) {
    case MuLevel.base:
      return BoxDecoration(
        color: fill ?? MuColors.bg0,
        borderRadius: BorderRadius.circular(radius),
        border: Border.all(color: border ?? MuColors.line),
      );
    case MuLevel.raised:
      return BoxDecoration(
        color: fill ?? MuColors.bg0,
        borderRadius: BorderRadius.circular(radius),
        border: Border.all(color: border ?? MuColors.lineStrong),
      );
    case MuLevel.floating:
      return BoxDecoration(
        color: fill ?? MuColors.bg1,
        borderRadius: BorderRadius.circular(radius),
        border: Border.all(color: border ?? MuColors.lineStrong),
        boxShadow: MuColors.isLight ? null : const [BoxShadow(color: Color(0x99000000), blurRadius: 14, offset: Offset(0, 4))],
      );
  }
}

ThemeData buildMuTheme() {
  final scheme = (MuColors.isLight ? const ColorScheme.light() : const ColorScheme.dark()).copyWith(
    primary: MuColors.primary,
    onPrimary: MuColors.onPrimary,
    primaryContainer: MuColors.bg3,
    onPrimaryContainer: MuColors.ink1,
    secondary: MuColors.ink2,
    onSecondary: MuColors.bg0,
    secondaryContainer: MuColors.bg3,
    onSecondaryContainer: MuColors.ink1,
    tertiary: MuColors.signal,
    onTertiary: MuColors.onSignal,
    tertiaryContainer: MuColors.signalSoft,
    onTertiaryContainer: MuColors.ink1,
    error: MuColors.danger,
    onError: MuColors.onDanger,
    errorContainer: MuColors.bg2,
    onErrorContainer: MuColors.danger,
    surface: MuColors.bg0,
    onSurface: MuColors.ink1,
    onSurfaceVariant: MuColors.ink2,
    surfaceDim: MuColors.bg0,
    surfaceBright: MuColors.bg3,
    surfaceContainerLowest: MuColors.bg0,
    surfaceContainerLow: MuColors.bg1,
    surfaceContainer: MuColors.bg1,
    surfaceContainerHigh: MuColors.bg2,
    surfaceContainerHighest: MuColors.bg3,
    outline: MuColors.lineStrong,
    outlineVariant: MuColors.line,
    shadow: const Color(0xFF000000),
    scrim: const Color(0xFF000000),
    inverseSurface: MuColors.ink1,
    onInverseSurface: MuColors.bg0,
    inversePrimary: MuColors.bg3,
    surfaceTint: const Color(0x00000000),
  );
  final base = ThemeData(
    brightness: MuColors.isLight ? Brightness.light : Brightness.dark,
    useMaterial3: true,
    fontFamily: MuText.ui,
    colorScheme: scheme,
    scaffoldBackgroundColor: MuColors.bg0,
    canvasColor: MuColors.bg0,
    splashFactory: NoSplash.splashFactory,
    highlightColor: MuColors.press,
    dividerColor: MuColors.line,
    pageTransitionsTheme: const PageTransitionsTheme(
      builders: {
        TargetPlatform.android: MuPageTransitionsBuilder(),
      },
    ),
    textSelectionTheme: TextSelectionThemeData(
      cursorColor: MuColors.ink1,
      selectionColor: MuColors.ink1.withValues(alpha: 0.3),
      selectionHandleColor: MuColors.ink1,
    ),
    progressIndicatorTheme: ProgressIndicatorThemeData(
      color: MuColors.ink1,
      linearTrackColor: MuColors.lineStrong,
      circularTrackColor: const Color(0x00000000),
    ),
    switchTheme: SwitchThemeData(
      thumbColor: WidgetStateProperty.resolveWith(
        (s) => s.contains(WidgetState.selected) ? MuColors.bg0 : MuColors.ink2,
      ),
      trackColor: WidgetStateProperty.resolveWith(
        (s) => s.contains(WidgetState.selected) ? MuColors.ink1 : MuColors.bg3,
      ),
      trackOutlineColor: WidgetStateProperty.resolveWith(
        (s) => s.contains(WidgetState.selected) ? MuColors.ink1 : MuColors.lineStrong,
      ),
    ),
    segmentedButtonTheme: SegmentedButtonThemeData(
      style: ButtonStyle(
        minimumSize: const WidgetStatePropertyAll(Size(48, 48)),
        textStyle: WidgetStatePropertyAll(MuText.label),
        side: WidgetStatePropertyAll(BorderSide(color: MuColors.lineStrong)),
        shape: WidgetStatePropertyAll(RoundedRectangleBorder(borderRadius: MuRadius.rSm)),
        backgroundColor: WidgetStateProperty.resolveWith((s) => s.contains(WidgetState.selected) ? MuColors.bg3 : MuColors.bg0),
        foregroundColor: WidgetStateProperty.resolveWith((s) => s.contains(WidgetState.selected) ? MuColors.ink1 : MuColors.ink2),
      ),
    ),
    checkboxTheme: CheckboxThemeData(
      fillColor: WidgetStateProperty.resolveWith(
        (s) => s.contains(WidgetState.selected) ? MuColors.ink1 : Colors.transparent,
      ),
      checkColor: WidgetStatePropertyAll(MuColors.bg0),
      side: BorderSide(color: MuColors.ink3, width: 1.5),
    ),
    snackBarTheme: SnackBarThemeData(
      backgroundColor: MuColors.bg3,
      contentTextStyle: MuText.bodySmall.copyWith(color: MuColors.ink1),
      behavior: SnackBarBehavior.floating,
      shape: RoundedRectangleBorder(
        borderRadius: MuRadius.rMd,
        side: BorderSide(color: MuColors.lineStrong),
      ),
    ),
    dialogTheme: DialogThemeData(
      backgroundColor: MuColors.bg2,
      surfaceTintColor: Colors.transparent,
      shape: RoundedRectangleBorder(
        borderRadius: MuRadius.rLg,
        side: BorderSide(color: MuColors.lineStrong),
      ),
      titleTextStyle: MuText.headline,
      contentTextStyle: MuText.bodySmall,
    ),
    bottomSheetTheme: BottomSheetThemeData(
      backgroundColor: MuColors.bg1,
      surfaceTintColor: Colors.transparent,
      modalBackgroundColor: MuColors.bg1,
      showDragHandle: false,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(top: Radius.circular(MuRadius.sheet)),
      ),
    ),
    tooltipTheme: TooltipThemeData(
      decoration: BoxDecoration(color: MuColors.bg3, borderRadius: MuRadius.rSm),
      textStyle: MuText.caption.copyWith(color: MuColors.ink1),
    ),
  );
  return base.copyWith(
    textTheme: base.textTheme.apply(bodyColor: MuColors.ink1, displayColor: MuColors.ink1),
  );
}
