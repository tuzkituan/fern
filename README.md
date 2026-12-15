# Fern

A code editor for GNOME with VS Code's keys and features in a minimal layout: one title bar (with the Git branch), a column of switches along the left edge for the sidebar's views (Files, Search, Source Control, Debug, Extensions), editor tabs, a bottom panel, and a status bar with the problems, caret position and language. Built with Rust, GTK 4, libadwaita, GtkSourceView 5 and VTE.

![Fern with a Rust file open, the Explorer on the left and inline blame on the first line](data/screenshots/fern.png)

## Features

- **Editing**: tabs, syntax highlighting, minimap, floating find and replace (case, whole word, regex), VS Code line commands (delete, move, copy, insert, select line, select next match, indent, go to bracket), cut or copy the whole line with nothing selected, toggle comment, zoom, session restore.
- **Multiple cursors and folding**: `Alt+click`, `Ctrl+Alt+↑/↓`, `Ctrl+D` (add the next match), `Ctrl+Shift+L` (all matches), `Ctrl+U`; fold with the gutter arrows or `Ctrl+Shift+[` / `]`, `Ctrl+K Ctrl+0` / `Ctrl+K Ctrl+J`.
- **Brackets and guides**: auto-closing and overtyped brackets and quotes, bracket pair colors, indent guides.
- **Split editors**: `Ctrl+\` shows the file in up to three groups; `Ctrl+1/2/3` focus a group, `Ctrl+Alt+←/→` move the tab. Single clicks in the Explorer and in search results open preview tabs.
- **Markdown preview**: `Ctrl+Shift+V`, or beside the source with `Ctrl+K V`; it follows typing and scrolling. **Zen mode**: `Ctrl+K Z`, Escape twice to leave.
- **Explorer**: file tree with git colors, new, rename, trash and copy path, plus OUTLINE and TIMELINE sections.
- **Folders of projects**: open a folder holding several projects (or repositories) and each one gets its own language servers, runner, debugger, tasks and terminals, following the active file. Source Control shows the active file's repository, with a picker to switch.
- **Project settings**: a project's `.vscode/settings.json` sets tab size, spaces, format on save, code actions on save, trimming and final newline for its files (also per language, as `"[typescript]": {...}`). Code actions on save (`source.fixAll.eslint`, `source.organizeImports`, `source.addMissingImports`) run before formatting, from Settings or the project's settings.
- **Quick open and commands**: `Ctrl+P` fuzzy file finder, `Ctrl+Shift+P` command palette, `Ctrl+G` go to line, `Ctrl+Shift+O` go to symbol, `Ctrl+R` recent folders.
- **Search and replace in files**: `Ctrl+Shift+F` / `Ctrl+Shift+H`, honours `.gitignore`, with case, whole word and regex.
- **Source control**: changes and staged changes, stage, unstage and discard, commit, pull, push, fetch, sync, stash, side-by-side diffs and change bars in the gutter. Click a change bar (or `Alt+F3`) to see that change with Stage and Revert. Inline blame on the caret line, a branch picker that creates and deletes branches, and a COMMITS history whose files open as diffs.
- **Terminal**: `` Ctrl+` `` opens one in the project folder; `` Ctrl+Shift+` `` adds more and `Ctrl+Shift+5` splits. `Ctrl+F` finds in the output, `Ctrl+click` opens URLs and `file:line:col` links. `Ctrl+Shift+C` / `Ctrl+Shift+V` copy and paste.
- **Tasks**: Tasks: Run Task lists the tasks of Cargo, package.json, pubspec.yaml, Makefiles and `.vscode/tasks.json`; `Ctrl+Shift+B` runs the default build task. Errors in the output (rustc, gcc, clang, tsc, eslint, dart) go to Problems.
- **Language servers**: diagnostics and a Problems panel (`F8` to step through), completion, hover, go to definition (`F12`, `Ctrl+click`), rename (`F2`), format (`Shift+Alt+F`, or on save), references (`Shift+F12`), peek definition (`Alt+F12`), workspace symbols (`Ctrl+T`), quick fixes (`Ctrl+.`), signature help and inlay hints, plus breadcrumbs and sticky scroll. Completion takes snippets with tab stops and auto-imports. A file can have several servers (Tailwind and ESLint beside TypeScript).
- **Extensions**: a language is a folder with an `extension.toml` (its language servers, where to find them, how to install them, their settings) and VS Code snippet files; no code. Built in: Dart/Flutter (with closing labels such as `// Padding`, and Flutter snippets like `stless`), TypeScript/JavaScript with JSX (TypeScript 7's own server or typescript-language-server, project copy in `node_modules` first, React snippets like `rfc`), HTML, CSS, JSON, Tailwind, ESLint, Rust, Python, C/C++ and Go. A missing server offers an Install button. Prettier and Biome format on save and with `Shift+Alt+F` in projects that use them (their own copy and config), before the language server's formatting. An extension can also declare a runner: Dart's runs Flutter apps with `F5` on a device picked in the title bar, shows them in the Run panel, hot reloads on save (`Ctrl+Shift+F5` restarts, `Shift+F5` stops). Extensions can also add palette commands and log streams for the Logs panel (level and text filters, pause, clear): the Android extension installs and launches the APK on a device from `adb` and shows logcat, for the whole device or just the app. Color swatches sit in the gutter for the color formats extensions declare (Dart `Color(0x…)`, `Color.fromRGBO`, `Colors.blue`; CSS hex, `rgb()`, `hsl()`); clicking one opens a color picker and writes the new color in the same format. Extensions can declare debug adapters too: `F5` debugs with the project's (Flutter apps on a device, other Dart programs and Node scripts from the open file; Node's js-debug is offered for install the first time), with breakpoints (`F9` or a click left of the line numbers), stepping (`F10`, `F11`, `Shift+F11`), a Run and Debug view (`Ctrl+Shift+D`) with variables, call stack and breakpoints, and a Debug Console to evaluate expressions; `.vscode/launch.json` configurations are used when present (a picker when there are several, including `node-terminal` ones such as `npm run start:dev`), and saving hot reloads while debugging. NestJS services run and debug with `F5` without any setup, and Jest tests get a play mark in the gutter to run or debug each one. `Ctrl+F5` runs without debugging. The Extensions view (`Ctrl+Shift+X`) lists them with a switch each; press **+** there (or run Extensions: New Extension) to make your own from a template, or add or replace extensions in `~/.config/fern/extensions/` and reload. [EXTENSIONS.md](EXTENSIONS.md) walks through making one and describes every field; *Extensions: Open Guide* shows it inside Fern.
- **Shell environment**: started from the app grid, Fern still finds what your shell's startup files add to `PATH` (flutter, bun, node), as VS Code does.
- **Settings**: a searchable Settings tab (`Ctrl+,`) for theme, editor themes, font, tabs, wrapping, whitespace, ruler, auto save, format on save, excludes, terminal and language servers, plus a Keyboard Shortcuts view (`Ctrl+K Ctrl+S`).

## Install

From [Releases](https://github.com/tuzkituan/fern/releases), for Ubuntu 25.04, Debian 13, Fedora 42, Arch or newer (Fern needs libadwaita 1.7):

- Debian and Ubuntu: `sudo apt install ./fern_<version>_amd64.deb`
- Fedora and openSUSE: `sudo dnf install ./fern-<version>-1.x86_64.rpm`
- Arch: `sudo pacman -U fern-<version>-1-x86_64.pkg.tar.zst`
- Any other: unpack `fern-<version>-<arch>-linux.tar.gz` and run `./install.sh` (to `~/.local`, or set `PREFIX`).

Installed from a package, Fern tells you when a release is out and the package manager updates it. Otherwise it updates itself: on start it installs a new release in the background and asks you to restart. Settings, under Updates, can make it only notify or stop looking; *Help: Check for Updates* looks at any time.

## Build

Ubuntu or Debian:

```sh
sudo apt install libgtk-4-dev libadwaita-1-dev libgtksourceview-5-dev libvte-2.91-gtk4-dev
cargo build --release
./target/release/fern [FOLDER] [FILE...]
```

To install it with a launcher in the app grid, run `./install.sh` (to `~/.local`, or set `PREFIX`).

To publish a release, run `./release.sh <version>` on `main` with a clean tree: it bumps the version, tags, builds, pushes and uploads the GitHub release the updater installs from. It needs `gh`.

## Settings

`Ctrl+,` opens the Settings tab; changes apply right away and are saved to `~/.config/fern/settings.toml`, which you can also edit by hand (Preferences: Open Settings (TOML)).

## Shortcuts

Fern uses VS Code's default Linux keybindings, including `Ctrl+K` chords (`Ctrl+K Ctrl+O` open folder, `Ctrl+K S` save all, `Ctrl+K W` close all, `Ctrl+K Ctrl+T` color theme). A focused terminal keeps its own keys, except the workbench ones VS Code also passes through (`Ctrl+P`, `Ctrl+Shift+P`, `` Ctrl+` ``, `Ctrl+B`, `Ctrl+J` and the view shortcuts). The full list is in Settings, under Keyboard Shortcuts.

## Not yet

Code extensions (Fern's extensions are declarative) and remote editing. Inlay hints sit at the end of the line rather than inside it (GtkSourceView cannot put text mid-line), and preview tabs are marked with an eye icon instead of an italic title.

## License

MIT
