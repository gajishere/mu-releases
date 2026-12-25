// ignore_for_file: deprecated_member_use
//
// Single place that imports Flutter's Material library. On Flutter 3.50.3 `package:flutter/material.dart`
// is still shipped in the SDK and works, but is annotated as deprecated in favour of the separately
// published `package:material_ui`. Adding that package is not required by the SDK, so the whole UI imports
// this file instead; swapping the export below is the only change needed to migrate later.
export 'package:flutter/material.dart';
