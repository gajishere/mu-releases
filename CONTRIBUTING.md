# Contributing to mu

Bug reports, ideas and pull requests are welcome. For anything bigger than a small fix, please [open an issue](https://github.com/gajishere/mu-releases/issues/new/choose) first, so nobody builds something that doesn't fit.

## Set up

Follow [Build from source](README.md#build-from-source). While you work, keep your test copy away from your real sessions by giving it its own folder:

```powershell
$env:MU_CONFIG_DIR = "$env:TEMP\mu-dev"
cargo run
```

Run the tests before you open a pull request:

```powershell
cargo test --locked --bins --tests
```

`cargo run --example playground` opens a window for trying out interface pieces on their own.

## Pull requests

- One change per pull request, with a line on what was wrong and how you checked it.
- For anything visible, add a picture before and after, in a dark and a light theme.
- Code that decides what an agent may do (`src/backend/policy.rs`, the approval hooks) or that saves sessions (`src/storage/`) needs a test.
- New dependencies need a good reason. After changing them, run `python tools/third-party-licenses.py`.

The Android app has its own tests ([how to build it](mobile/README.md)): run `flutter test --exclude-tags golden` in `mobile/mu_mobile`.

By contributing you agree that your work is released under the [MIT License](LICENSE).
