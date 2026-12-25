import '../material.dart';
import '../theme.dart';
import 'common.dart';

/// Screen title row: optional back button, title with an optional second line, icon actions on the right.
class MuTopBar extends StatelessWidget {
  const MuTopBar({super.key, required this.title, this.subtitle, this.back = false, this.leading, this.actions = const []});

  final String title;
  final String? subtitle;
  final bool back;
  final Widget? leading;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) {
    return Container(
      constraints: const BoxConstraints(minHeight: 56),
      padding: EdgeInsets.fromLTRB(back ? 0 : MuSpace.x4, MuSpace.x1, MuSpace.x1, MuSpace.x1),
      child: Row(
        children: [
          if (back)
            MuIconButton(icon: Icons.arrow_back_rounded, label: 'Back', color: MuColors.ink1, onPressed: () => Navigator.of(context).maybePop()),
          if (leading != null) ...[leading!, const SizedBox(width: MuSpace.x3)],
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                Semantics(header: true, child: Text(title, style: MuText.title, maxLines: 1, overflow: TextOverflow.ellipsis)),
                if (subtitle != null && subtitle!.isNotEmpty)
                  Text(subtitle!, style: MuText.caption, maxLines: 1, overflow: TextOverflow.ellipsis),
              ],
            ),
          ),
          ...actions,
        ],
      ),
    );
  }
}
