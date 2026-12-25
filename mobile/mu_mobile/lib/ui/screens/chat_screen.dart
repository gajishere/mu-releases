import 'dart:math' as math;

import '../core_scope.dart';
import '../errors.dart';
import '../material.dart';
import '../widgets/approval_card.dart';
import '../widgets/chat_extras.dart';
import '../widgets/next_step.dart';
import '../widgets/queue_strip.dart';
import '../widgets/checklist_card.dart';
import '../widgets/composer.dart';
import '../widgets/question_card.dart';
import '../widgets/transcript.dart';

enum _Slot { transcript, group, composer }

/// Composer at the bottom, the status/decision group above the composer (capped at [groupFraction]
/// of the height AND at what the composer leaves over, scrolling inside), the transcript in what remains.
/// Doing this in one layout pass means a tall approval card, a huge font or the keyboard can never overflow.
class _ChatLayout extends MultiChildLayoutDelegate {
  _ChatLayout(this.groupFraction);
  final double groupFraction;

  @override
  void performLayout(Size size) {
    final w = size.width;
    final composer = layoutChild(_Slot.composer, BoxConstraints(minWidth: w, maxWidth: w, maxHeight: size.height));
    final room = math.max(0.0, size.height - composer.height);
    final group = layoutChild(
        _Slot.group, BoxConstraints(minWidth: w, maxWidth: w, maxHeight: math.min(size.height * groupFraction, room)));
    final transcriptH = math.max(0.0, room - group.height);
    layoutChild(_Slot.transcript, BoxConstraints.tight(Size(w, transcriptH)));
    positionChild(_Slot.transcript, Offset.zero);
    positionChild(_Slot.group, Offset(0, transcriptH));
    positionChild(_Slot.composer, Offset(0, transcriptH + group.height));
  }

  @override
  bool shouldRelayout(_ChatLayout old) => old.groupFraction != groupFraction;
}

/// Chat tab: transcript, then a bottom group (next step, steps, queue, approval / question) and the
/// composer. Every part listens to exactly the store listenables it needs, so typing or a streaming token
/// rebuilds only its own part.
///
/// The bottom group is capped (40% of the height, 60% while a decision card shows, 30% with the keyboard) and
/// scrolls, anchored to the composer. The measured height of group + composer is published to [MuSnackAnchor]
/// so snackbars float above them instead of covering the composer.
class ChatScreen extends StatefulWidget {
  const ChatScreen({super.key});

  @override
  State<ChatScreen> createState() => _ChatScreenState();
}

class _ChatScreenState extends State<ChatScreen> {
  final GlobalKey<TranscriptState> _transcript = GlobalKey<TranscriptState>();
  final GlobalKey _group = GlobalKey();
  final GlobalKey _composer = GlobalKey();

  double _heightOf(GlobalKey k) {
    final box = k.currentContext?.findRenderObject();
    return box is RenderBox && box.hasSize ? box.size.height : 0;
  }

  void _measure() {
    if (!mounted) return;
    MuSnackAnchor.owner = this;
    MuSnackAnchor.bottomGroupHeight = _heightOf(_group) + _heightOf(_composer);
  }

  @override
  void dispose() {
    if (identical(MuSnackAnchor.owner, this)) MuSnackAnchor.bottomGroupHeight = 0;
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final store = CoreScope.of(context).store;
    WidgetsBinding.instance.addPostFrameCallback((_) => _measure());
    final keyboard = MediaQuery.viewInsetsOf(context).bottom > 0;
    return ListenableBuilder(
      listenable: Listenable.merge([store.approval, store.question]),
      builder: (context, _) {
        // The status rows are hidden while a card needs an answer: the group is anchored to the
        // composer, so when it overflows they would peek out half-clipped at the top.
        final waiting = store.approval.value != null || store.question.value != null;
        return CustomMultiChildLayout(
          delegate: _ChatLayout(waiting ? 1 : (keyboard ? 0.3 : 0.4)),
          children: [
            LayoutId(id: _Slot.transcript, child: Transcript(key: _transcript)),
            LayoutId(
              id: _Slot.group,
              // When a card does not fit it starts at its top, and every new request starts there again: the
              // command has to pass the screen before Approve can be reached.
              child: KeyedSubtree(
                  key: _group,
                  child: ListView(
                    key: ValueKey(store.approval.value?.id ?? store.question.value?.id),
                    shrinkWrap: true,
                    reverse: !waiting,
                    padding: EdgeInsets.zero,
                    children: [
                      Column(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          if (!keyboard && !waiting) const NextStep(),
                          if (!keyboard && !waiting) const SideTasks(),
                          if (!keyboard && !waiting) const CheckStrip(),
                          if (!keyboard && !waiting) const ChecklistCard(),
                          if (!waiting) const QueueStrip(),
                          const ApprovalCard(),
                          const QuestionCard(),
                        ],
                      ),
                    ],
                  )),
            ),
            LayoutId(
              id: _Slot.composer,
              child: Composer(key: _composer, onSent: () => _transcript.currentState?.followLatest()),
            ),
          ],
        );
      },
    );
  }
}
