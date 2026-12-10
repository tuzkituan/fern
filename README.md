# Fern

A code editor for GNOME, laid out like VS Code: activity bar, sidebar, editor tabs, a bottom panel and a status bar. Built with Rust, GTK 4, libadwaita, GtkSourceView 5 and VTE.

## Features

- **Editing**: tabs, syntax highlighting, minimap, floating find and replace (case, whole word, regex), VS Code line commands (delete, move, copy, insert, select line, select next match, indent, go to bracket), cut or copy the whole line with nothing selected, toggle comment, zoom, session restore.
- **Explorer**: file tree with git colors, new, rename, trash and copy path.
- **Quick open and commands**: `Ctrl+P` fuzzy file finder, `Ctrl+Shift+P` command palette, `Ctrl+G` go to line, `Ctrl+Shift+O` go to symbol, `Ctrl+R` recent folders.
- **Search and replace in files**: `Ctrl+Shift+F` / `Ctrl+Shift+H`, honours `.gitignore`, with case, whole word and regex.
- **Source control**: changes and staged changes, stage, unstage and discard, commit, pull, push, fetch, branch checkout, side-by-side diffs and change bars in the gutter.
- **Terminal**: `` Ctrl+` `` opens one in the project folder; `` Ctrl+Shift+` `` adds more. `Ctrl+Shift+C` / `Ctrl+Shift+V` copy and paste.
- **Language servers**: diagnostics and a Problems panel (`F8` to step through), completion, hover, go to definition (`F12`, `Ctrl+click`), rename (`F2`), format (`Shift+Alt+F`, or on save). rust-analyzer, pyright, typescript-language-server, clangd and gopls are set up out of the box and start when they are on `PATH`.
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

Multiple cursors (`Ctrl+D` moves the selection to the next match instead of adding a cursor), preview tabs, split editors, code folding, extensions and remote editing.

## License

MIT
