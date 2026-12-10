# Fern

A code editor for GNOME, laid out like VS Code: activity bar, sidebar, editor tabs, a bottom panel and a status bar. Built with Rust, GTK 4, libadwaita, GtkSourceView 5 and VTE.

## Features

- **Editing**: tabs, syntax highlighting, minimap, floating find and replace (case, whole word, regex), VS Code line commands (delete, move, copy, insert, select line, select next match, indent, go to bracket), cut or copy the whole line with nothing selected, toggle comment, zoom, session restore.
- **Multiple cursors and folding**: `Alt+click`, `Ctrl+Alt+↑/↓`, `Ctrl+D` (add the next match), `Ctrl+Shift+L` (all matches), `Ctrl+U`; fold with the gutter arrows or `Ctrl+Shift+[` / `]`, `Ctrl+K Ctrl+0` / `Ctrl+K Ctrl+J`.
- **Brackets and guides**: auto-closing and overtyped brackets and quotes, bracket pair colors, indent guides.
- **Split editors**: `Ctrl+\` shows the file in up to three groups; `Ctrl+1/2/3` focus a group, `Ctrl+Alt+←/→` move the tab. Single clicks in the Explorer open preview tabs.
- **Markdown preview**: `Ctrl+Shift+V`, or beside the source with `Ctrl+K V`; it follows typing and scrolling. **Zen mode**: `Ctrl+K Z`, Escape twice to leave.
- **Explorer**: file tree with git colors, new, rename, trash and copy path, plus OPEN EDITORS and OUTLINE sections.
- **Quick open and commands**: `Ctrl+P` fuzzy file finder, `Ctrl+Shift+P` command palette, `Ctrl+G` go to line, `Ctrl+Shift+O` go to symbol, `Ctrl+R` recent folders.
- **Search and replace in files**: `Ctrl+Shift+F` / `Ctrl+Shift+H`, honours `.gitignore`, with case, whole word and regex.
- **Source control**: changes and staged changes, stage, unstage and discard, commit, pull, push, fetch, sync, stash, side-by-side diffs and change bars in the gutter. Click a change bar (or `Alt+F3`) to see that change with Stage and Revert. Inline blame on the caret line, a branch picker that creates and deletes branches, and a COMMITS history whose files open as diffs.
- **Terminal**: `` Ctrl+` `` opens one in the project folder; `` Ctrl+Shift+` `` adds more and `Ctrl+Shift+5` splits. `Ctrl+F` finds in the output, `Ctrl+click` opens URLs and `file:line:col` links. `Ctrl+Shift+C` / `Ctrl+Shift+V` copy and paste.
- **Tasks**: Tasks: Run Task lists the tasks of Cargo, package.json, pubspec.yaml, Makefiles and `.vscode/tasks.json`; `Ctrl+Shift+B` runs the default build task. Errors in the output (rustc, gcc, clang, tsc, eslint, dart) go to Problems.
- **Language servers**: diagnostics and a Problems panel (`F8` to step through), completion, hover, go to definition (`F12`, `Ctrl+click`), rename (`F2`), format (`Shift+Alt+F`, or on save), references (`Shift+F12`), peek definition (`Alt+F12`), workspace symbols (`Ctrl+T`), quick fixes (`Ctrl+.`), signature help and inlay hints, plus breadcrumbs and sticky scroll. rust-analyzer, pyright, typescript-language-server, clangd and gopls are set up out of the box and start when they are on `PATH`.
- **Settings**: a searchable Settings tab (`Ctrl+,`) for theme, editor themes, font, tabs, wrapping, whitespace, ruler, auto save, format on save, excludes, terminal and language servers, plus a Keyboard Shortcuts view (`Ctrl+K Ctrl+S`).

## Build

Ubuntu or Debian:

```sh
sudo apt install libgtk-4-dev libadwaita-1-dev libgtksourceview-5-dev libvte-2.91-gtk4-dev
cargo build --release
./target/release/fern [FOLDER] [FILE...]
```

## Settings

`Ctrl+,` opens the Settings tab; changes apply right away and are saved to `~/.config/fern/settings.toml`, which you can also edit by hand (Preferences: Open Settings (TOML)).

## Shortcuts

Fern uses VS Code's default Linux keybindings, including `Ctrl+K` chords (`Ctrl+K Ctrl+O` open folder, `Ctrl+K S` save all, `Ctrl+K W` close all, `Ctrl+K Ctrl+T` color theme). A focused terminal keeps its own keys, except the workbench ones VS Code also passes through (`Ctrl+P`, `Ctrl+Shift+P`, `` Ctrl+` ``, `Ctrl+B`, `Ctrl+J` and the view shortcuts). The full list is in Settings, under Keyboard Shortcuts.

## Not yet

Extensions, remote editing and a debugger. Inlay hints sit at the end of the line rather than inside it (GtkSourceView cannot put text mid-line), and preview tabs are marked with an eye icon instead of an italic title.

## License

MIT
