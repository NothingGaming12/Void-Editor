# Published package manifests

The finished winget and Scoop manifests of each stable release, exactly as
`scripts/make-package-manifests.py` writes them from the release's published
`SHA256SUMS` (no template fields left). They are what gets submitted:

- `winget/manifests/n/NothingGaming12/VoidEditor/<version>/` is copied as is
  to the same path in [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs).
- `scoop/void-editor.json` is the newest version, copied to `bucket/void-editor.json`
  in [NothingGaming12/scoop-void](https://github.com/NothingGaming12/scoop-void).

The templates are in [../winget/](../winget/) and [../scoop/](../scoop/); change those,
never a published version here. To add a release:

```sh
python scripts/make-package-manifests.py v1.0.1 --out packaging/published
```

[docs/RELEASING.md](../../docs/RELEASING.md) (sections 7 and 8) has the checks and the
submission steps. `scripts/test_release.py` checks that every file here is complete.
