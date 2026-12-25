import 'dart:async';

import 'package:flutter/services.dart';

import '../protocol/protocol.dart';
import '../state/session_store.dart';
import 'material.dart';
import 'theme.dart';

/// Human sentence for a failed command [Reply] (known codes mapped, unknown ones shown verbatim, trimmed).
String humanError(Reply r) => humanErrorCode(r.error, isUnknownAction: r.isUnknownAction);

String humanErrorCode(String code, {bool isUnknownAction = false}) {
  if (isUnknownAction) return 'Your desktop app is too old for this action. Update Mu on the desktop.';
  switch (code) {
    case 'timeout':
      return 'The desktop did not answer in time. It may be busy; check it and try again.';
    case 'disconnected' || 'not_connected' || 'closed':
      return 'Not connected to the desktop right now.';
    case 'too_large':
      return 'That is too large to send in one go.';
    case 'busy':
      return 'The phone link is busy. Try again in a moment.';
    case 'invalid_json' || 'bad_reply':
      return 'The desktop sent something the phone could not read. Update both apps.';
    case 'unsupported':
      return 'Your desktop app is too old for this action. Update Mu on the desktop.';
    case 'session_mismatch':
      return 'The desktop switched sessions. Check and try again.';
    case 'abi_mismatch':
      return "This app build doesn't match its native library. Reinstall the app.";
    case 'arg_too_long':
      return 'That value is too long for the phone link. Scan the QR code again.';
    case 'snapshot_too_large':
      return 'The desktop sent more than the phone can show. Update Mu on the desktop.';
    case 'overflow':
      return 'The phone link was overloaded and dropped that answer. Check the desktop, then try again.';
    case 'stale_approval':
      return 'That approval already expired or was handled on the desktop.';
    case 'approval_too_fresh':
      return 'The desktop ignored the tap because the request just appeared. Try again in a moment.';
    case 'bypass_needs_confirm':
      return 'Switching approvals off needs your confirmation first.';
    case 'use_approve_with_confirm':
      return 'Approvals can only be switched off while approving a request.';
    case 'request_id_required':
      return 'The approval id was missing. Wait for the next snapshot and try again.';
    case 'no_pending_approval':
      return 'Nothing is waiting for approval any more.';
    case 'session_not_found':
      return 'That session no longer exists on the desktop.';
    case 'empty_title':
      return 'A session name cannot be empty.';
    case 'cannot_archive_only_visible_session':
      return 'The only visible session cannot be archived. Start another one first.';
    case 'run_active':
      return 'A run is active. Stop it or wait for it to finish first.';
    case 'entry_not_found':
      return 'Those earlier messages are no longer available.';
    case 'open_session_to_approve':
      return 'That command is too long to approve from here. Open the session to read all of it first.';
    case 'stale_question':
      return 'That question was already answered or replaced.';
    case 'folder_not_allowed':
      return 'That folder is not in use on the desktop any more. Pick another one.';
    case 'file_not_found':
      return 'That file has no changes any more.';
    case 'protected_file':
      return 'The desktop protects this file, so its content is not sent to the phone.';
    case 'queue_item_not_found':
      return 'That message was already sent or removed.';
    case 'not_a_chat':
      return 'This session is already in a project.';
    case 'not_in_chat':
      return 'A chat has no modes. Continue it in a project first.';
    case 'task_not_found':
      return 'That suggestion was already started or dismissed.';
    case 'tool_not_found':
      return 'The desktop has no more details of this step.';
    case 'no_folder':
      return 'A check needs a project folder.';
    case 'review_active':
      return 'A review is running. Stop it or wait for it to finish first.';
    case 'nothing_to_retry':
      return 'There is nothing to retry in this session.';
    case 'no_plan':
      return 'There is no plan to run in this session.';
    case 'worker_not_found':
      return 'That worker is gone.';
    case 'stage_not_found':
      return 'That stage no longer exists.';
    case 'unknown_model' || 'unknown_effort':
      return 'The desktop does not know that model setting.';
    case 'error' || '':
      return 'The desktop reported an error.';
  }
  final t = code.trim();
  return t.length > 180 ? '${t.substring(0, 180)}…' : t;
}

/// After a command was refused because the desktop moved on (other session, expired approval): pulls a
/// fresh snapshot so the screen catches up. Fire and forget.
void refreshIfStale(SessionStore store, Reply r) {
  if (r.isSessionMismatch || r.isStaleApproval || r.error == 'stale_question' || r.error == 'queue_item_not_found') unawaited(store.refresh());
}

/// Where snackbars float: above the chat's bottom group (cards + composer), not over it. The chat screen
/// reports the measured height; the shell says whether the chat tab is the visible one.
abstract final class MuSnackAnchor {
  /// The chat screen that measured last: while one session replaces another, two are mounted for a moment.
  static Object? owner;
  static double bottomGroupHeight = 0;
  static bool onChat = true;
  static double get inset => onChat ? bottomGroupHeight : 0;
}

/// Floating snackbar in the app style. Safe to call with a stale context only when [mounted] was checked.
void showMuSnack(BuildContext context, String message, {bool error = false, SnackBarAction? action}) {
  final m = ScaffoldMessenger.maybeOf(context);
  if (m == null) return;
  m.hideCurrentSnackBar();
  m.showSnackBar(
    SnackBar(
      margin: EdgeInsets.fromLTRB(MuSpace.x4, 0, MuSpace.x4, MuSpace.x2 + MuSnackAnchor.inset),
      duration: Duration(seconds: error || action != null ? 5 : 3),
      action: action,
      content: Row(
        children: [
          if (error) ...[
            Icon(Icons.error_outline_rounded, size: 18, color: MuColors.danger),
            const SizedBox(width: MuSpace.x2),
          ],
          Expanded(child: Text(message, style: MuText.bodySmall.copyWith(color: MuColors.ink1))),
        ],
      ),
    ),
  );
}

/// Copies [text] and confirms with a snackbar.
Future<void> copyWithToast(BuildContext context, String text, {String what = 'Copied'}) async {
  await Clipboard.setData(ClipboardData(text: text));
  if (context.mounted) showMuSnack(context, what);
}
