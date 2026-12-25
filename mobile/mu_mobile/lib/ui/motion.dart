/// How things move. One place for pages, tabs, sheets, menus and the session drawer, so they feel like one app: short,
/// no overshoot, a few pixels of travel with a cross-fade, and anything you can drag follows the finger.
///
/// "Remove animations" in Android's settings is honoured by Flutter itself: every controller here then runs in no time.
library;

import 'dart:math' as math;

import 'package:flutter/physics.dart';

import 'material.dart';
import 'theme.dart';
import 'widgets/common.dart';

/// A critically damped spring as a curve: most of the way in the first 40%, then a soft landing.
class _Settle extends Curve {
  const _Settle();
  static const _k = 7.8;
  static double _at(double t) => 1 - (1 + _k * t) * math.exp(-_k * t);

  @override
  double transformInternal(double t) => _at(t) / _at(1);
}

const Curve kSettle = _Settle();

/// How far a page or tab travels while it cross-fades.
const double _kShift = 12;

// -- pages ---------------------------------------------------------------------------------------------------------

/// Pages slide a little and cross-fade. Android's own back gesture (the page follows the finger) stays as it is.
class MuPageTransitionsBuilder extends PageTransitionsBuilder {
  const MuPageTransitionsBuilder();
  static const _back = PredictiveBackPageTransitionsBuilder();

  @override
  Duration get transitionDuration => MuMotion.page;

  @override
  Widget buildTransitions<T>(PageRoute<T> route, BuildContext context, Animation<double> animation, Animation<double> secondaryAnimation, Widget child) {
    final moved = AnimatedBuilder(
      animation: Listenable.merge([animation, secondaryAnimation]),
      child: child,
      builder: (context, child) {
        final held = route.popGestureInProgress;
        final v = held ? 1.0 : MuMotion.out.transform(animation.value);
        final under = MuMotion.out.transform(secondaryAnimation.value);
        return Opacity(
          opacity: v,
          child: Transform.translate(offset: Offset(_kShift * (1 - v) - (held ? 0 : _kShift * under), 0), child: child),
        );
      },
    );
    // Outside a back gesture the builder below must add nothing: it sees a finished animation.
    return _back.buildTransitions(route, context, _GestureOnly(route, animation), kAlwaysDismissedAnimation, moved);
  }
}

class _GestureOnly extends Animation<double> with AnimationWithParentMixin<double> {
  _GestureOnly(this.route, this.parent);
  final PageRoute<dynamic> route;
  @override
  final Animation<double> parent;

  @override
  double get value => route.popGestureInProgress ? parent.value : 1;
  @override
  AnimationStatus get status => route.popGestureInProgress ? parent.status : AnimationStatus.completed;
}

// -- tabs ----------------------------------------------------------------------------------------------------------

/// Tabs that keep their state. The new one slides in from its side while the old one fades out.
class MuTabStack extends StatefulWidget {
  const MuTabStack({super.key, required this.index, required this.pages});
  final int index;

  /// Null: not opened yet, so not built.
  final List<Widget?> pages;

  @override
  State<MuTabStack> createState() => _MuTabStackState();
}

class _MuTabStackState extends State<MuTabStack> with SingleTickerProviderStateMixin {
  late final AnimationController _c = AnimationController(vsync: this, duration: MuMotion.page, value: 1)
    ..addStatusListener((s) {
      if (s.isCompleted) setState(() {});
    });
  late int _from = widget.index;

  @override
  void didUpdateWidget(MuTabStack old) {
    super.didUpdateWidget(old);
    if (old.index == widget.index) return;
    _from = old.index;
    _c.forward(from: 0);
  }

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final dir = widget.index >= _from ? 1.0 : -1.0;
    final v = CurvedAnimation(parent: _c, curve: MuMotion.out);
    return Stack(
      children: [
        for (final (i, page) in widget.pages.indexed)
          if (page != null)
            Positioned.fill(
              key: ValueKey('tab$i'),
              child: Offstage(
                offstage: i != widget.index && (i != _from || _c.isCompleted),
                child: IgnorePointer(
                  ignoring: i != widget.index,
                  child: AnimatedBuilder(
                    animation: v,
                    child: page,
                    builder: (context, child) {
                      final on = i == widget.index;
                      return Opacity(
                        opacity: on ? v.value : 1 - v.value,
                        child: Transform.translate(offset: Offset(_kShift * dir * (on ? 1 - v.value : -v.value), 0), child: child),
                      );
                    },
                  ),
                ),
              ),
            ),
      ],
    );
  }
}

// -- show and hide -------------------------------------------------------------------------------------------------

/// Opens and closes [child] by height, with a fade. Closed, it is not built.
class MuExpand extends StatelessWidget {
  const MuExpand({super.key, required this.open, required this.builder});
  final bool open;
  final WidgetBuilder builder;

  @override
  Widget build(BuildContext context) => MuSize(
        duration: MuMotion.d(context, MuMotion.base),
        curve: kSettle,
        alignment: Alignment.topCenter,
        child: AnimatedSwitcher(
          duration: MuMotion.d(context, MuMotion.fast),
          layoutBuilder: (now, before) => Stack(
            alignment: Alignment.topCenter,
            children: [
              // The leaving content must not hold the old height open.
              for (final b in before) Positioned(left: 0, right: 0, top: 0, child: b),
              if (now != null) now,
            ],
          ),
          child: open
              ? KeyedSubtree(key: const ValueKey(true), child: builder(context))
              : const SizedBox(key: ValueKey(false), width: double.infinity),
        ),
      );
}

/// A new row rises a few pixels while it fades in. Only its first build counts.
class MuEnter extends StatefulWidget {
  const MuEnter({super.key, required this.animate, required this.child});
  final bool animate;
  final Widget child;

  @override
  State<MuEnter> createState() => _MuEnterState();
}

class _MuEnterState extends State<MuEnter> with SingleTickerProviderStateMixin {
  late final AnimationController _c = AnimationController(vsync: this, duration: MuMotion.base, value: widget.animate ? 0 : 1);

  @override
  void initState() {
    super.initState();
    if (widget.animate) _c.forward();
  }

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
        animation: _c,
        child: widget.child,
        builder: (context, child) {
          final v = MuMotion.out.transform(_c.value);
          return Opacity(opacity: v, child: Transform.translate(offset: Offset(0, 10 * (1 - v)), child: child));
        },
      );
}

// -- bottom sheets -------------------------------------------------------------------------------------------------

/// Every bottom sheet of the app. The keyboard goes down while it comes up. [builder] returns a [MuSheet] or a
/// [MuTallSheet]: both keep their close button on screen whatever is scrolled.
Future<T?> showMuSheet<T>(BuildContext context, WidgetBuilder builder) {
  FocusManager.instance.primaryFocus?.unfocus();
  return showModalBottomSheet<T>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    clipBehavior: Clip.antiAlias, // the header paints over the rounded corners otherwise
    sheetAnimationStyle: const AnimationStyle(
      duration: Duration(milliseconds: 300),
      reverseDuration: Duration(milliseconds: 200),
      curve: kSettle,
      reverseCurve: Curves.easeInCubic,
    ),
    builder: builder,
  );
}

/// Handle, close button, title. Never part of what scrolls.
class MuSheetHeader extends StatelessWidget {
  const MuSheetHeader(this.title, {super.key, this.trailing});
  final String title;
  final Widget? trailing;

  @override
  Widget build(BuildContext context) => ColoredBox(
        color: MuColors.bg1,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const SheetHandle(),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: MuSpace.x2),
              child: Row(
                children: [
                  MuIconButton(
                    icon: Icons.close_rounded,
                    label: 'Close',
                    color: MuColors.ink1,
                    filled: true,
                    onPressed: () => Navigator.of(context).maybePop(),
                  ),
                  Expanded(
                    child: Semantics(
                      header: true,
                      child: Text(title, style: MuText.headline, textAlign: TextAlign.center, maxLines: 1, overflow: TextOverflow.ellipsis),
                    ),
                  ),
                  SizedBox(width: 48, child: trailing),
                ],
              ),
            ),
            const SizedBox(height: MuSpace.x1),
          ],
        ),
      );
}

/// A sheet as tall as its content, up to the screen. [child] scrolls; [footer] stays below it.
class MuSheet extends StatelessWidget {
  const MuSheet({super.key, required this.title, required this.child, this.footer});
  final String title;
  final Widget child;
  final Widget? footer;

  @override
  Widget build(BuildContext context) => Padding(
        padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            MuSheetHeader(title),
            Flexible(
              child: SingleChildScrollView(
                padding: EdgeInsets.only(bottom: footer == null ? MuSpace.x3 + MediaQuery.viewPaddingOf(context).bottom : 0),
                // Loading, errors and longer lists change the height smoothly.
                child: MuSize(
                  duration: MuMotion.d(context, const Duration(milliseconds: 240)),
                  curve: kSettle,
                  alignment: Alignment.topCenter,
                  child: SizedBox(width: double.infinity, child: child),
                ),
              ),
            ),
            if (footer != null)
              Padding(
                padding: EdgeInsets.fromLTRB(MuSpace.x4, MuSpace.x3, MuSpace.x4, MuSpace.x4 + MediaQuery.viewPaddingOf(context).bottom),
                child: footer,
              ),
          ],
        ),
      );
}

/// A sheet with two stops, about half and full. It follows the finger from anywhere, the header included, and scrolls
/// once it is full. Drag it down, tap outside, or use the close button to leave.
class MuTallSheet extends StatelessWidget {
  const MuTallSheet({super.key, required this.title, required this.slivers});
  final String title;
  final List<Widget> slivers;

  @override
  Widget build(BuildContext context) => DraggableScrollableSheet(
        expand: false,
        initialChildSize: 0.55,
        minChildSize: 0.25,
        maxChildSize: 1,
        snap: true,
        snapSizes: const [0.55],
        snapAnimationDuration: MuMotion.d(context, const Duration(milliseconds: 260)),
        builder: (context, controller) => CustomScrollView(
          controller: controller,
          slivers: [
            PinnedHeaderSliver(child: MuSheetHeader(title)),
            ...slivers,
            SliverToBoxAdapter(child: SizedBox(height: MuSpace.x4 + MediaQuery.viewPaddingOf(context).bottom)),
          ],
        ),
      );
}

// -- menus ---------------------------------------------------------------------------------------------------------

/// A menu that grows out of the button [anchor] belongs to, from its top right corner.
Future<void> showMuMenu(BuildContext anchor, WidgetBuilder builder) {
  final box = anchor.findRenderObject()! as RenderBox;
  final nav = Navigator.of(anchor);
  final area = nav.context.findRenderObject()! as RenderBox;
  final corner = box.localToGlobal(box.size.bottomRight(Offset.zero), ancestor: area);
  return nav.push(_MenuRoute(right: math.max(MuSpace.x2, area.size.width - corner.dx), top: corner.dy, builder: builder));
}

class _MenuRoute extends PopupRoute<void> {
  _MenuRoute({required this.right, required this.top, required this.builder});
  final double right, top;
  final WidgetBuilder builder;

  @override
  Color? get barrierColor => null;
  @override
  bool get barrierDismissible => true;
  @override
  String? get barrierLabel => 'Close menu';
  @override
  Duration get transitionDuration => const Duration(milliseconds: 130);
  @override
  Duration get reverseTransitionDuration => const Duration(milliseconds: 90);

  @override
  Widget buildPage(BuildContext context, Animation<double> animation, Animation<double> secondaryAnimation) {
    final pad = MediaQuery.viewPaddingOf(context);
    return Align(
      alignment: Alignment.topRight,
      child: Padding(
        padding: EdgeInsets.only(right: right, top: top, bottom: pad.bottom + MuSpace.x4, left: MuSpace.x4),
        child: _Grow(
          animation: animation,
          child: Container(
            width: 304,
            decoration: BoxDecoration(
              color: MuColors.bg1,
              borderRadius: BorderRadius.circular(MuRadius.xl),
              border: Border.all(color: MuColors.lineStrong),
              boxShadow: [BoxShadow(color: Color(MuColors.isLight ? 0x24000000 : 0x99000000), blurRadius: 28, offset: const Offset(0, 10))],
            ),
            clipBehavior: Clip.antiAlias,
            child: Material(
              type: MaterialType.transparency,
              child: SingleChildScrollView(padding: const EdgeInsets.symmetric(vertical: MuSpace.x2), child: builder(context)),
            ),
          ),
        ),
      ),
    );
  }
}

/// Opening scales from the corner; closing only fades.
class _Grow extends StatelessWidget {
  const _Grow({required this.animation, required this.child});
  final Animation<double> animation;
  final Widget child;

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
        animation: animation,
        child: child,
        builder: (context, child) {
          final v = MuMotion.out.transform(animation.value);
          final closing = animation.status == AnimationStatus.reverse || animation.status == AnimationStatus.dismissed;
          return Opacity(
            opacity: v,
            child: Transform.scale(scale: closing ? 1 : 0.87 + 0.13 * v, alignment: Alignment.topRight, child: child),
          );
        },
      );
}

// -- drawer --------------------------------------------------------------------------------------------------------

/// A drawer that follows the finger from anywhere on the page. The page behind it steps back: a little to the right,
/// slightly smaller, rounded and dimmed.
class MuDrawer extends StatefulWidget {
  const MuDrawer({super.key, required this.drawer, required this.child, this.enabled = true});
  final WidgetBuilder drawer;
  final Widget child;
  final bool enabled;

  static MuDrawerState? of(BuildContext context) => context.findAncestorStateOfType<MuDrawerState>();

  @override
  State<MuDrawer> createState() => MuDrawerState();
}

class MuDrawerState extends State<MuDrawer> with SingleTickerProviderStateMixin {
  late final AnimationController _c = AnimationController(vsync: this)
    ..addStatusListener((_) {
      // Opened or closed: Back means something else now.
      final shown = _c.value > 0;
      if (shown != _shown && mounted) setState(() => _shown = shown);
    });
  bool _shown = false;
  double _width = 300;

  static final _spring = SpringDescription.withDampingRatio(mass: 1, stiffness: 1100);

  void open() {
    FocusManager.instance.primaryFocus?.unfocus();
    _go(1);
  }

  void close() => _go(0);

  void _go(double to, [double velocity = 0]) {
    if (MediaQuery.maybeDisableAnimationsOf(context) == true) {
      setState(() {
        _c.value = to;
        _shown = to > 0;
      });
      return;
    }
    if (to > 0 && !_shown) setState(() => _shown = true);
    _c.animateWith(SpringSimulation(_spring, _c.value, to, velocity, snapToEnd: true)).whenComplete(() {
      if (mounted && to == 0) setState(() => _shown = false);
    });
  }

  void _drag(DragUpdateDetails d) {
    final next = (_c.value + d.primaryDelta! / _width).clamp(0.0, 1.0);
    if (next > 0 && !_shown) {
      FocusManager.instance.primaryFocus?.unfocus();
      setState(() => _shown = true);
    }
    _c.value = next;
  }

  void _drop(DragEndDetails d) {
    final v = d.primaryVelocity! / _width;
    if (_c.value == 0 && v <= 0) return setState(() => _shown = false);
    _go(v.abs() > 1.2 ? (v > 0 ? 1 : 0) : (_c.value > 0.5 ? 1 : 0), v);
  }

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    _width = math.min(MediaQuery.sizeOf(context).width * 0.86, 360);
    final drag = widget.enabled || _shown;
    return PopScope(
      canPop: !_shown,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop && _shown) close();
      },
      child: GestureDetector(
        onHorizontalDragUpdate: drag ? _drag : null,
        onHorizontalDragEnd: drag ? _drop : null,
        onHorizontalDragCancel: drag ? () => _shown ? _go(_c.value > 0.5 ? 1 : 0) : null : null,
        child: ColoredBox(
          color: const Color(0xFF000000),
          child: Stack(
            children: [
              Positioned.fill(
                child: AnimatedBuilder(
                  animation: _c,
                  child: ExcludeSemantics(excluding: _shown, child: IgnorePointer(ignoring: _shown, child: widget.child)),
                  builder: (context, child) {
                    final v = _c.value;
                    return Transform.translate(
                      offset: Offset(10 * v, 0),
                      child: Transform.scale(
                        scale: 1 - 0.03 * v,
                        child: ClipRRect(
                          borderRadius: BorderRadius.circular(28 * math.min(1, v * 4)),
                          clipBehavior: v == 0 ? Clip.none : Clip.antiAlias,
                          child: child,
                        ),
                      ),
                    );
                  },
                ),
              ),
              if (_shown) ...[
                Positioned.fill(
                  child: Semantics(
                    label: 'Close the list',
                    button: true,
                    child: GestureDetector(
                      behavior: HitTestBehavior.opaque,
                      onTap: close,
                      child: FadeTransition(opacity: _c, child: const ColoredBox(color: Color(0x80000000))),
                    ),
                  ),
                ),
                Positioned(
                  top: 0,
                  bottom: 0,
                  left: 0,
                  width: _width,
                  child: AnimatedBuilder(
                    animation: _c,
                    child: DecoratedBox(
                      decoration: BoxDecoration(color: MuColors.bg0, border: Border(right: BorderSide(color: MuColors.line))),
                      child: Material(type: MaterialType.transparency, child: widget.drawer(context)),
                    ),
                    builder: (context, child) => Transform.translate(offset: Offset(-_width * (1 - _c.value), 0), child: child),
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

/// [AnimatedSize], or just the child when animations are off: with no duration it would change its size while it is
/// being laid out.
class MuSize extends StatelessWidget {
  const MuSize({super.key, required this.duration, this.curve = kSettle, this.alignment = Alignment.topCenter, required this.child});
  final Duration duration;
  final Curve curve;
  final Alignment alignment;
  final Widget child;

  @override
  Widget build(BuildContext context) => duration == Duration.zero
      ? child
      : AnimatedSize(duration: duration, curve: curve, alignment: alignment, child: child);
}
