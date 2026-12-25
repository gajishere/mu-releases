import '../../protocol/protocol.dart';
import '../../state/session_store.dart';
import '../errors.dart';
import '../format.dart';
import '../material.dart';
import '../squad_logic.dart';
import '../theme.dart';
import 'common.dart';
import 'pressable.dart';
import 'provider_mark.dart';

/// Bottom sheet to change the model and effort of one stage of the chain (`models` + `set_stage_model`).
/// Everything is disabled with an explanation while a run is active (the desktop refuses it then).
Future<void> showStageModelSheet(
  BuildContext context, {
  required SessionStore store,
  required int stage,
  required StageNode node,
}) {
  return showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    builder: (ctx) => _StageModelSheet(store: store, stage: stage, node: node),
  );
}

class _StageModelSheet extends StatefulWidget {
  const _StageModelSheet({required this.store, required this.stage, required this.node});
  final SessionStore store;
  final int stage;
  final StageNode node;

  @override
  State<_StageModelSheet> createState() => _StageModelSheetState();
}

class _StageModelSheetState extends State<_StageModelSheet> {
  ModelCatalog? _catalog;
  bool _loading = true;
  bool _saving = false;
  String? _modelId;
  late String _effort = normalizeEffort(widget.node.effort);
  String _error = '';

  /// The session the sheet was opened for (guard id of the change).
  late final String _sid;

  @override
  void initState() {
    super.initState();
    _sid = widget.store.sessionId;
    _load();
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _error = '';
    });
    final c = await widget.store.loadModels();
    if (!mounted) return;
    setState(() {
      _loading = false;
      _catalog = c;
      if (c == null) {
        _error = 'Could not load the model list from the desktop.';
      } else {
        for (final m in c.models) {
          if (m.name == widget.node.model || m.id == widget.node.model) _modelId = m.id;
        }
      }
    });
  }

  Future<void> _save() async {
    final id = _modelId;
    if (id == null || _saving) return;
    setState(() {
      _saving = true;
      _error = '';
    });
    final r = await widget.store.setStageModel(widget.stage, id, _effort, sessionId: _sid);
    if (!r.ok) refreshIfStale(widget.store, r);
    if (!mounted) return;
    if (r.ok) {
      Navigator.of(context).pop();
      showMuSnack(context, 'Stage updated.');
    } else {
      setState(() {
        _saving = false;
        _error = humanError(r);
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final running = widget.store.header.value.running;
    final c = _catalog;
    final role = widget.node.role.isEmpty ? 'Stage ${widget.stage + 1}' : widget.node.role;
    final maxH = MediaQuery.sizeOf(context).height * 0.86;
    final providers = <String>[];
    if (c != null) {
      for (final m in c.models) {
        if (!providers.contains(m.provider)) providers.add(m.provider);
      }
    }
    return ConstrainedBox(
      constraints: BoxConstraints(maxHeight: maxH),
      child: Padding(
        padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            const SheetHandle(),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: MuSpace.x4),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Semantics(header: true, child: Text('Change model / effort', style: MuText.headline)),
                  const SizedBox(height: 2),
                  Text('$role  ·  now ${widget.node.model}${widget.node.effort.isEmpty ? '' : ' · ${widget.node.effort}'}', style: MuText.caption),
                  if (running)
                    Container(
                      margin: const EdgeInsets.only(top: MuSpace.x3),
                      padding: const EdgeInsets.all(MuSpace.x3),
                      decoration: muSurface(MuLevel.raised, border: MuColors.warnLine),
                      child: Row(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Icon(Icons.lock_outline_rounded, size: 16, color: MuColors.warn),
                          const SizedBox(width: MuSpace.x2),
                          Expanded(
                            child: Text(
                              'A run is active, so the desktop will not change models now. Wait for it to finish or stop it.',
                              style: MuText.bodySmall,
                            ),
                          ),
                        ],
                      ),
                    ),
                ],
              ),
            ),
            const SizedBox(height: MuSpace.x2),
            Flexible(
              child: _loading
                  ? Padding(
                      padding: const EdgeInsets.all(MuSpace.x8),
                      child: Center(child: CircularProgressIndicator(strokeWidth: 2, color: MuColors.signal)),
                    )
                  : ListView(
                      shrinkWrap: true,
                      padding: const EdgeInsets.fromLTRB(MuSpace.x4, MuSpace.x2, MuSpace.x4, MuSpace.x2),
                      children: [
                        if (c == null)
                          Padding(
                            padding: const EdgeInsets.symmetric(vertical: MuSpace.x4),
                            child: Column(
                              children: [
                                Text(_error, style: MuText.bodySmall, textAlign: TextAlign.center),
                                const SizedBox(height: MuSpace.x2),
                                MuButton(label: 'Retry', onPressed: _load),
                              ],
                            ),
                          )
                        else ...[
                          const SectionLabel('Effort'),
                          const SizedBox(height: MuSpace.x2),
                          Wrap(
                            spacing: MuSpace.x2,
                            runSpacing: MuSpace.x2,
                            children: [
                              for (final e in c.efforts)
                                MuChip(
                                  label: effortLabel(e),
                                  selected: _effort == e,
                                  semanticLabel: 'Effort ${effortLabel(e)}${_effort == e ? ', selected' : ''}',
                                  onTap: running ? null : () => setState(() => _effort = e),
                                ),
                            ],
                          ),
                          for (final p in providers) ...[
                            const SizedBox(height: MuSpace.x4),
                            SectionLabel(_providerName(p)),
                            const SizedBox(height: MuSpace.x1),
                            for (final m in c.models.where((m) => m.provider == p))
                              _ModelRow(
                                model: m,
                                selected: m.id == _modelId,
                                enabled: !running,
                                onTap: () => setState(() => _modelId = m.id),
                              ),
                          ],
                        ],
                      ],
                    ),
            ),
            if (_error.isNotEmpty && c != null)
              Padding(
                padding: const EdgeInsets.fromLTRB(MuSpace.x4, MuSpace.x2, MuSpace.x4, 0),
                child: Text(_error, style: MuText.bodySmall.copyWith(color: MuColors.danger)),
              ),
            Padding(
              // Clear of the system navigation bar / gesture area (the sheet's safe area only covers the top).
              padding: EdgeInsets.fromLTRB(MuSpace.x4, MuSpace.x4, MuSpace.x4, MuSpace.x4 + MediaQuery.viewPaddingOf(context).bottom),
              child: MuButton(
                label: 'Save',
                kind: MuButtonKind.primary,
                expand: true,
                loading: _saving,
                onPressed: (running || _modelId == null || c == null) ? null : _save,
              ),
            ),
          ],
        ),
      ),
    );
  }

  static String _providerName(String p) => switch (providerOf(p)) {
        'claude' => 'Claude',
        'openai' => 'Codex (OpenAI)',
        'gemini' => 'Gemini',
        'grok' => 'Grok',
        _ => p.isEmpty ? 'Other' : p,
      };
}

class _ModelRow extends StatelessWidget {
  const _ModelRow({required this.model, required this.selected, required this.enabled, required this.onTap});
  final ModelOption model;
  final bool selected, enabled;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    return Pressable(
      radius: MuRadius.sm,
      selected: selected,
      semanticLabel: '${model.name.isEmpty ? model.id : model.name}${selected ? ', selected' : ''}',
      onTap: enabled ? onTap : null,
      child: Container(
        width: double.infinity,
        padding: const EdgeInsets.symmetric(vertical: MuSpace.x2),
        child: Row(
          children: [
            ProviderMark(provider: model.provider, model: model.id, size: 16),
            const SizedBox(width: MuSpace.x3),
            Expanded(
              child: Text(
                model.name.isEmpty ? model.id : model.name,
                style: MuText.body.copyWith(color: selected ? MuColors.ink1 : MuColors.ink2, fontWeight: selected ? FontWeight.w500 : FontWeight.w400),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            if (selected) Icon(Icons.check_rounded, size: 20, color: MuColors.ink1),
          ],
        ),
      ),
    );
  }
}
