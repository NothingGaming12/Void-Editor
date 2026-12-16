# scoop-void

[Scoop](https://scoop.sh) bucket for [Void Editor](https://github.com/NothingGaming12/Void-Editor), a fast, native video editor.

```powershell
scoop bucket add void https://github.com/NothingGaming12/scoop-void
scoop install void/void-editor
```

Update with `scoop update void-editor`. Settings, caches and caption models live in `%APPDATA%\void-editor` and `%LOCALAPPDATA%\void-editor`; `scoop uninstall void-editor` keeps them. Needs a 64-bit processor with AVX2.

New versions are added automatically by the Excavator workflow from the project's GitHub releases. Problems with the editor itself: <https://github.com/NothingGaming12/Void-Editor/issues>.
