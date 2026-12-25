import 'package:flutter/services.dart';
import 'package:mobile_scanner/mobile_scanner.dart';

import '../material.dart';
import '../theme.dart';
import '../widgets/common.dart';

/// Camera page that returns a `mu-pair://` ticket (or null when dismissed).
class QrScanScreen extends StatefulWidget {
  const QrScanScreen({super.key});

  @override
  State<QrScanScreen> createState() => _QrScanScreenState();
}

class _QrScanScreenState extends State<QrScanScreen> {
  final MobileScannerController _controller = MobileScannerController(
    detectionSpeed: DetectionSpeed.noDuplicates,
    facing: CameraFacing.back,
    formats: const [BarcodeFormat.qrCode],
  );
  bool _done = false;
  bool _wrong = false;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _onDetect(BarcodeCapture capture) {
    if (_done) return;
    for (final code in capture.barcodes) {
      final raw = code.rawValue;
      if (raw != null && raw.startsWith('mu-pair://')) {
        _done = true;
        HapticFeedback.mediumImpact();
        Navigator.of(context).pop(raw);
        return;
      }
    }
    if (!_wrong) setState(() => _wrong = true);
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      backgroundColor: MuColors.bg0,
      body: SafeArea(
        child: Column(
          children: [
            Row(
              children: [
                MuIconButton(icon: Icons.arrow_back_rounded, label: 'Back', color: MuColors.ink1, onPressed: () => Navigator.of(context).pop()),
                Expanded(child: Text('Scan the QR code', style: MuText.headline)),
                MuIconButton(icon: Icons.flashlight_on_outlined, label: 'Toggle flashlight', onPressed: () => _controller.toggleTorch()),
              ],
            ),
            Expanded(
              child: Stack(
                children: [
                  MobileScanner(
                    controller: _controller,
                    errorBuilder: (context, error) => _CameraError(error: error, onRetry: _controller.start),
                    onDetect: _onDetect,
                  ),
                  IgnorePointer(
                    child: Center(
                      child: Container(
                        width: 248,
                        height: 248,
                        decoration: BoxDecoration(
                          borderRadius: MuRadius.rLg,
                          border: Border.all(color: MuColors.signal, width: 2),
                        ),
                      ),
                    ),
                  ),
                  Positioned(
                    left: MuSpace.x4,
                    right: MuSpace.x4,
                    bottom: MuSpace.x6,
                    child: Container(
                      padding: const EdgeInsets.all(MuSpace.x3),
                      decoration: muSurface(MuLevel.floating),
                      child: Text(
                        _wrong
                            ? 'That is not a Mu pairing code. Open Settings, Remote Control in Mu Desktop and scan the code shown there.'
                            : 'In Mu Desktop open Settings, Remote Control and point the camera at the QR code.',
                        style: MuText.bodySmall.copyWith(color: _wrong ? MuColors.warn : MuColors.ink2),
                        textAlign: TextAlign.center,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _CameraError extends StatelessWidget {
  const _CameraError({required this.error, required this.onRetry});
  final MobileScannerException error;
  final Future<void> Function() onRetry;

  @override
  Widget build(BuildContext context) {
    final denied = error.errorCode == MobileScannerErrorCode.permissionDenied;
    final detail = error.errorDetails?.message;
    return Center(
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: MuSpace.x6),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.videocam_off_outlined, size: 36, color: MuColors.ink2),
            const SizedBox(height: MuSpace.x3),
            Text(
              denied ? 'Camera access is blocked' : 'The camera could not start',
              textAlign: TextAlign.center,
              style: MuText.headline,
            ),
            const SizedBox(height: MuSpace.x2),
            Text(
              denied
                  ? 'Allow the camera for Mu in Android Settings, or go back and paste the pairing ticket instead.'
                  : 'Close other apps that use the camera and try again, or go back and paste the pairing ticket.${detail != null && detail.isNotEmpty ? '\n($detail)' : ''}',
              textAlign: TextAlign.center,
              style: MuText.bodySmall,
            ),
            const SizedBox(height: MuSpace.x4),
            MuButton(label: 'Try again', kind: MuButtonKind.primary, onPressed: () => onRetry()),
            const SizedBox(height: MuSpace.x2),
            MuButton(label: 'Paste ticket instead', onPressed: () => Navigator.of(context).pop()),
          ],
        ),
      ),
    );
  }
}
