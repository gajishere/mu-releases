import '../core_scope.dart';
import '../material.dart';
import 'common.dart';

/// Asks for confirmation, then forgets the paired desktop (disconnect, clear ticket and cached state).
/// Returns true if the desktop was forgotten.
Future<bool> confirmForgetDesktop(BuildContext context) async {
  final core = CoreScope.of(context);
  final host = core.connection.host.isEmpty ? 'this desktop' : core.connection.host;
  final ok = await confirmDialog(
    context,
    title: 'Forget $host?',
    message: 'This phone disconnects and deletes its pairing with $host. '
        'To use it again you will need to scan a new QR code from Mu Desktop.',
    confirmLabel: 'Forget',
    destructive: true,
  );
  if (!ok) return false;
  await core.forget();
  return true;
}
