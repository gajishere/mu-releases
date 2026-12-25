import 'package:flutter/services.dart';

import '../material.dart';
import '../theme.dart';

/// Tappable area with a >= 48 dp hit target, a visible pressed state (scale + overlay, both
/// transform/opacity only), a focus ring for keyboard/switch access, and a Semantics button.
class Pressable extends StatefulWidget {
  const Pressable({
    super.key,
    required this.child,
    required this.onTap,
    this.onLongPress,
    this.semanticLabel,
    this.minSize = const Size(48, 48),
    this.radius = MuRadius.md,
    this.haptic = false,
    this.selected,
    this.toggled,
    this.dimDisabled = true,
  });

  /// Switch semantics (on / off) for toggle rows; null for plain buttons.
  final bool? toggled;

  /// Icon-only controls dim when disabled; filled buttons draw their own readable disabled state instead.
  final bool dimDisabled;

  final Widget child;
  final VoidCallback? onTap;
  final VoidCallback? onLongPress;

  /// Replaces the child's own text for screen readers (required for icon-only buttons).
  final String? semanticLabel;
  final Size minSize;
  final double radius;
  final bool haptic;
  final bool? selected;

  @override
  State<Pressable> createState() => _PressableState();
}

class _PressableState extends State<Pressable> {
  bool _down = false;
  bool _focus = false;

  bool get _enabled => widget.onTap != null || widget.onLongPress != null;

  void _tap() {
    if (widget.haptic) HapticFeedback.selectionClick();
    widget.onTap?.call();
  }

  @override
  Widget build(BuildContext context) {
    final r = BorderRadius.circular(widget.radius);
    final visual = AnimatedScale(
      // A full-width row only lights up; a button also gives a little.
      scale: _down && widget.radius > 0 ? 0.965 : 1,
      duration: MuMotion.d(context, _down ? const Duration(milliseconds: 60) : MuMotion.base),
      curve: MuMotion.out,
      child: Stack(
        children: [
          widget.child,
          Positioned.fill(
            child: IgnorePointer(
              child: AnimatedOpacity(
                opacity: _down ? 1 : 0,
                // On at once, off softly.
                duration: _down ? Duration.zero : MuMotion.d(context, MuMotion.base),
                child: DecoratedBox(decoration: BoxDecoration(color: MuColors.press, borderRadius: r)),
              ),
            ),
          ),
          if (_focus)
            Positioned.fill(
              child: IgnorePointer(
                child: DecoratedBox(
                  decoration: BoxDecoration(
                    borderRadius: r,
                    border: Border.all(color: MuColors.ink1, width: 2),
                  ),
                ),
              ),
            ),
        ],
      ),
    );
    final body = Opacity(
      opacity: _enabled || !widget.dimDisabled ? 1 : 0.4,
      child: ConstrainedBox(
        constraints: BoxConstraints(minWidth: widget.minSize.width, minHeight: widget.minSize.height),
        child: Align(widthFactor: 1, heightFactor: 1, child: visual),
      ),
    );
    return Semantics(
      // Its own stop for TalkBack, not merged into the text or card around it.
      container: true,
      button: widget.toggled == null,
      toggled: widget.toggled,
      enabled: _enabled,
      selected: widget.selected,
      label: widget.semanticLabel,
      excludeSemantics: widget.semanticLabel != null,
      onTap: widget.onTap == null ? null : _tap,
      onLongPress: widget.onLongPress,
      child: FocusableActionDetector(
        enabled: _enabled,
        onShowFocusHighlight: (v) => setState(() => _focus = v),
        actions: {
          ActivateIntent: CallbackAction<ActivateIntent>(onInvoke: (_) {
            _tap();
            return null;
          }),
        },
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTapDown: _enabled ? (_) => setState(() => _down = true) : null,
          onTapCancel: _enabled ? () => setState(() => _down = false) : null,
          onTapUp: _enabled ? (_) => setState(() => _down = false) : null,
          onTap: widget.onTap == null ? null : _tap,
          onLongPress: widget.onLongPress == null
              ? null
              : () {
                  HapticFeedback.selectionClick();
                  widget.onLongPress!();
                },
          child: body,
        ),
      ),
    );
  }
}
