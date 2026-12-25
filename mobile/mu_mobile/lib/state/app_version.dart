/// App version sent in the hello and shown in Settings. Keep in step with `pubspec.yaml`
/// (`flutter build --dart-define=MU_APP_VERSION=x.y.z` overrides it).
const kAppVersion = String.fromEnvironment('MU_APP_VERSION', defaultValue: '0.3.0');
