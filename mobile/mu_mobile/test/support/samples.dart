import 'dart:convert';

/// Deep copy so tests can mutate freely.
Map<String, dynamic> clone(Map<String, dynamic> m) => jsonDecode(jsonEncode(m)) as Map<String, dynamic>;

/// A legacy desktop snapshot (no proto): exactly the pre-release fields.
Map<String, dynamic> legacySnapshot({bool running = false, Map<String, dynamic>? approval}) => {
      'active_session_id': 's1',
      'running': running,
      'reviewing': false,
      'stopped_by_user': false,
      'plan_mode': false,
      'sessions': [
        {
          'id': 's1',
          'title': 'First',
          'project': 'mu',
          'branch': 'main',
          'running': running,
          'updated_at': '2026-01-01T10:00:00+00:00',
        },
      ],
      'active_session': {
        'id': 's1',
        'title': 'First',
        'project': 'mu',
        'working_dir': '/tmp/mu',
        'branch': 'main',
        'entries': [
          {'kind': 'prompt', 'text': 'hello', 'time': '10:00', 'badge': null},
          {
            'kind': 'turn',
            'id': 't1',
            'role': 'Lead',
            'model': 'Opus',
            'provider': 'claude',
            'effort': 'high',
            'body': 'hi there',
            'duration': '2s',
            'tokens': '1.2k',
            'streaming': false,
            'thinking': false,
            'thinking_ms': 0,
            'thought_text': '',
            'tools': [
              {'verb': 'Read', 'target': 'a.rs'},
            ],
          },
          {'kind': 'note', 'text': 'oops', 'is_error': true},
        ],
        'checklist': [
          {'title': 'one', 'status': 'done'},
          {'title': 'two', 'status': 'in_progress'},
          {'title': 'three', 'status': 'failed'},
        ],
        'active_workers': [
          {
            'id': 'w1',
            'role': 'Coder',
            'model': 'Sonnet',
            'status': 'running',
            'preview': 'working',
            'changed_files': 2,
          },
        ],
        'pending_approval': approval,
        'pending_approval_queued': 0,
        'pending_question': null,
        'nodes': [
          {'role': 'Lead', 'model': 'Opus', 'effort': 'high', 'sandbox': 'workspace', 'trigger': 'manual'},
        ],
      },
      'quotas': {
        'claude': {
          'five_hour': {'used_pct': 12.0, 'reset': '1h 2m'},
          'weekly': {'used_pct': 40.0, 'reset': '3d'},
          'plan': 'Max',
        },
        'codex': null,
        'gemini': null,
      },
    };

/// A proto-2 snapshot with every new field present.
Map<String, dynamic> proto2Snapshot({int attentionSeq = 1, bool running = true}) {
  final m = legacySnapshot(running: running);
  m['proto'] = 2;
  m['caps'] = ['ctx', 'lead', 'activity', 'delegated', 'git', 'queue', 'sessions_meta', 'models', 'reply_errors'];
  m['server_now_ms'] = 1000000;
  m['bypass'] = false;
  m['attention'] = {
    'seq': attentionSeq,
    'kind': 'approval',
    'session_id': 's1',
    'title': 'Approve?',
    'text': 'rm -rf build',
  };
  final s = (m['sessions'] as List).first as Map<String, dynamic>;
  s
    ..['status'] = 'running'
    ..['pinned'] = true
    ..['archived'] = false
    ..['needs_input'] = false;
  final a = m['active_session'] as Map<String, dynamic>;
  a
    ..['queued'] = 2
    ..['context'] = {'used': 1000, 'cap': 200000, 'pct': 0.5}
    ..['lead'] = {
      'wait': 'tool',
      'tool': {'verb': 'Bash', 'target': 'cargo test', 'since_ms': 500},
      'model_ms': 100,
      'tool_ms': 200,
      'workers_ms': 0,
      'elapsed_ms': 800,
    }
    ..['activity'] = {
      'total_ms': 800,
      'finished': false,
      'tracks': [
        {
          'name': 'Lead',
          'role': 'lead',
          'model': 'Opus',
          'provider': 'claude',
          'outcome': 'running',
          'model_ms': 100,
          'tool_ms': 200,
          'workers_ms': 0,
          'segs': [
            {'kind': 'thinking', 'start_ms': 0, 'end_ms': 100},
            {'kind': 'tool', 'start_ms': 100, 'end_ms': null},
          ],
        },
      ],
      'tools': [
        {'track': 0, 'verb': 'Bash', 'target': 'cargo test', 'start_ms': 100, 'end_ms': null},
      ],
    }
    ..['diff'] = {
      'files': 2,
      'added': 10,
      'removed': 3,
      'top': [
        {'path': 'src/a.rs', 'added': 8, 'removed': 1},
      ],
    }
    ..['delegated'] = [
      {
        'id': 's1-t1~dw1-0',
        'parent_id': 's1-t1',
        'wave': 1,
        'idx': 0,
        'role': 'Coder',
        'model': 'Sonnet',
        'provider': 'claude',
        'streaming': true,
        'body_tail': 'tail',
        'body_len': 4,
        'thinking': false,
        'tool_count': 1,
        'last_tool': {'verb': 'Edit', 'target': 'a.rs'},
        'duration': '3s',
      },
    ]
    ..['truncated_older'] = false
    ..['pending_approval'] = {
      'id': 'ap1',
      'title': 'Run command',
      'command': 'rm -rf build',
      'dangerous': true,
      'origin': 'lead',
    }
    ..['pending_approval_queued'] = 1
    ..['pending_question'] = {
      'active_idx': 0,
      'items': [
        {
          'question': 'Which?',
          'options': ['a', 'b'],
          'multi_select': true,
        },
      ],
    };
  (a['active_workers'] as List).first
    ..['task'] = 'do it'
    ..['duration_ms'] = 5000
    ..['tokens'] = 321
    ..['provider'] = 'claude'
    ..['activity'] = {
      'phase': 'tool',
      'tool': 'Bash',
      'arg': 'ls',
      'tool_started_ms': 999000,
      'phase_started_ms': 999000,
      'started_ms': 990000,
      'last_event_ms': 999500,
      'steps': 3,
      'model_ms': 10,
      'tool_ms': 20,
      'recent': [
        {'tool': 'Read', 'arg': 'x', 'ok': true, 'ms': 5},
      ],
      'slowest': [],
    };
  ((a['entries'] as List)[1] as Map<String, dynamic>)
    ..['body_truncated'] = false
    ..['body_len'] = 8
    ..['tokens_per_sec'] = 42.5;
  ((a['entries'] as List)[0] as Map<String, dynamic>)['id'] = 'p1';
  return m;
}
