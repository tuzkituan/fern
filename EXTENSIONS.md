# Writing Fern extensions

An extension is a folder with an `extension.toml` and, optionally, snippet files. There is no code: the manifest says which programs to run and how, and Fern does the rest. Everything language-specific in Fern, Dart and Flutter included, is an extension; the built-in ones in [`extensions/`](https://github.com/tuzkituan/fern/tree/main/extensions) are the best examples.

In Fern, *Extensions: Open Guide* (or the **?** button in the Extensions view) shows this page.

## Make one

1. Open the Extensions view (`Ctrl+Shift+X`) and press **+** (or run *Extensions: New Extension*). Fern makes a folder in `~/.config/fern/extensions/` from a template, for the language of the file you have open, and opens its `extension.toml`.
2. Uncomment and fill in what you need, save, and press **Reload** in the Extensions view.

A folder with the same `name` as a built-in extension replaces it, which is how you change one: copy it from `extensions/` and edit. Every extension has a switch in the Extensions view to turn it off.

## Walkthrough: Lua

Fern has no Lua support built in, so here it is added from scratch: snippets, then a language server, a formatter and a runner. Each step works on its own; stop wherever you have what you need.

**1. Create it.** Open a `.lua` file, press **+** in the Extensions view and name it `lua`. Fern makes `~/.config/fern/extensions/lua/` with an `extension.toml` and `snippets/lua.json`, already set to the `lua` language, and opens the manifest.

**2. Snippets.** Replace `snippets/lua.json` with your own:

```json
{
  "Function": {
    "prefix": "fn",
    "body": ["local function ${1:name}(${2})", "\t$0", "end"],
    "description": "A local function"
  }
}
```

Save, press **Reload** in the Extensions view, and type `fn` in a Lua file: the snippet is in the completion list, and Tab steps through its stops.

**3. A language server.** Uncomment the `[[language_server]]` section and point it at [lua-language-server](https://github.com/LuaLS/lua-language-server):

```toml
[[language_server]]
name = "lua-language-server"
languages = ["lua"]
command = ["lua-language-server"]
root_markers = [".luarc.json", ".git"]
install = "brew install lua-language-server"
```

Reload. The status bar shows the server *starting*, then problems, hover, completion and go to definition work. If it is not installed, a toast offers **Install**, which runs `install` in a terminal.

**4. A formatter.** [StyLua](https://github.com/JohnnyMorganz/StyLua) reads stdin and prints the result, which is what Fern expects:

```toml
[[formatter]]
name = "stylua"
languages = ["lua"]
command = ["stylua", "--stdin-filepath", "{file}", "-"]
activation = ["stylua.toml", ".stylua.toml"]
```

With `activation` set, it only formats projects that have a StyLua config; leave the list empty to format every Lua file. `Shift+Alt+F` formats, and so does saving with *Format on Save* on.

**5. A runner.** Make `F5` run the project:

```toml
[[runner]]
name = "Lua"
activation = ["main.lua"]
command = ["lua", "main.lua"]
```

In a project with a `main.lua`, `F5` runs it in the Run panel and `Shift+F5` stops it.

**6. Share it.** The extension is just the folder: copy `~/.config/fern/extensions/lua/` to another machine, or put it in a repo. Errors in the manifest show as a toast on reload (see [When something does not work](#when-something-does-not-work)).

## The manifest

```toml
name = "kotlin"                  # unique; the same name as a built-in replaces it
description = "Kotlin language server and snippets"
```

Then any number of the sections below, in any mix.

**Languages** are named by their language server ids: `javascript`, `typescript`, `javascriptreact`, `typescriptreact`, `python`, `c`, `cpp`, and otherwise the GtkSourceView id, which is usually the lowercase name (`dart`, `rust`, `go`, `kotlin`, `css`, `scss`, `html`, `json`, `yaml`, `markdown`). *Extensions: New Extension* fills in the id of the open file.

**Activation** lists limit a section to projects that have something: a file name (`tailwind.config.*`, with one `*` allowed, or a path such as `android/app/build.gradle*`), a dependency (`package.json#tailwindcss`), or text in a file (`pubspec.yaml#sdk: flutter`). They are looked up from the file's folder up to the project root. An empty list means every project.

### `[[snippets]]`

```toml
[[snippets]]
path = "snippets/kotlin.json"    # relative to the extension's folder
languages = ["kotlin"]
```

Snippet files use VS Code's format, so existing ones can be copied as they are:

```json
{
  "Data class": {
    "prefix": "dc",
    "body": ["data class ${1:Name}(", "    val ${2:id}: ${3:String},", ")"],
    "description": "A data class"
  }
}
```

`$1`, `${1:default}` and `$0` are tab stops (Tab moves between them); a stop that appears twice is mirrored.

### `[[language_server]]`

Completion, problems, hover, go to definition, rename, formatting, code actions and the rest, from any LSP server.

```toml
[[language_server]]
name = "kotlin"
languages = ["kotlin"]
command = ["kotlin-language-server"]
local = ["node_modules/.bin/x"]  # the project's own copy, tried first
root_markers = ["settings.gradle.kts", "settings.gradle"]
activation = []
install = "sdk install kotlin-language-server"   # offered when it is missing
primary = true                   # false: runs beside the main server (Tailwind, ESLint)
with_folder = false              # true: starts when the folder opens, so Problems covers unopened files
initialization_options = { someFlag = true }

[language_server.settings.kotlin]    # answers to workspace/configuration
compiler = { jvm = { target = "17" } }
```

A file can have one primary server and any number of others: their problems, completions and fixes are merged. In `initialization_options` and `settings`, `${rootUri}`, `${rootPath}` and `${rootName}` are filled in. Missing servers show a toast with an **Install** button that runs `install` in a terminal; nothing is installed without that click.

`[language_server.line_labels]` shows text a server sends for line ends, like Dart's `// Padding` closing labels: see `extensions/dart/extension.toml`.

### `[[formatter]]`

A program that reads the file on stdin and prints it formatted. It runs on save (with *Format on Save*) and with `Shift+Alt+F`, before the language server's formatting.

```toml
[[formatter]]
name = "prettier"
languages = ["javascript", "typescript", "css"]
command = ["prettier", "--stdin-filepath", "{file}"]   # {file}: the file's path
local = ["node_modules/.bin/prettier"]
activation = [".prettierrc", "package.json#prettier"]
```

### `[[command]]`

A shell script in the command palette, run in a terminal from the project folder.

```toml
[[command]]
title = "Android: Install and Launch APK"
activation = ["android/app/build.gradle*"]
device = true                    # asks for a device first; {device} is its id
run = '''
adb -s "{device}" install -r build/app/outputs/flutter-apk/app-debug.apk
'''
```

`{root}` is the project folder.

### `[[runner]]` and `[devices]`

What `F5` (without a debugger) and `Ctrl+F5` run, in the Run panel.

```toml
[[runner]]
name = "Flutter"
activation = ["pubspec.yaml#sdk: flutter"]
command = ["flutter", "run", "-d", "{device}"]
reload = "r"                     # typed into the program to reload...
restart = "R"                    # ...restart (Ctrl+Shift+F5)...
stop = "q"                       # ...and stop (Shift+F5); else Ctrl+C
reload_on_save = ["dart"]        # saving these reloads

[runner.devices]                 # the status bar's device picker
command = ["flutter", "devices", "--machine"]
id = "id"                        # JSON fields of each device...
name = "name"
detail = "targetPlatform"
```

For a command that prints text instead of JSON, give `pattern`, a regex with `id`, `name` and `detail` groups run on each line. A top-level `[devices]` (with its own `activation`) gives devices to projects whose runner has none: see `extensions/android/extension.toml`.

### `[[log]]`

A stream for the Logs panel, with a level filter and a text filter.

```toml
[[log]]
name = "Logcat"
device = true
command = ["adb", "-s", "{device}", "logcat", "-v", "threadtime"]
level_pattern = '^\S+ \S+\s+\d+\s+\d+ ([VDIWEF]) '   # group 1: the level
levels = ["V", "D", "I", "W", "E", "F"]             # lowest first
```

### `[[debugger]]`

A Debug Adapter Protocol adapter: `F5` debugs with it, with breakpoints, stepping, variables, the call stack and the Debug Console.

```toml
[[debugger]]
name = "Dart"
type = "dart"                    # launch.json configurations of this type are used
activation = ["pubspec.yaml"]
command = ["dart", "debug_adapter"]
device = false
reload_request = ""              # custom requests for reload and restart (Flutter: hotReload)
restart_request = ""
reload_on_save = []

[debugger.arguments]             # the launch request
program = "${file}"              # ${file}, ${workspaceFolder}, ${device}
cwd = "${workspaceFolder}"
```

Adapters that serve DAP over TCP set `connect = "tcp"` and put `${port}` in `command`; child sessions they ask for are opened on the same port. `requires` names a file the adapter needs (`${home}` works there and in `command`), and `install` is offered when it is missing. Programs the adapter asks to run in a terminal (`runInTerminal`) open in a Terminal tab.

A launch.json configuration of the debugger's own `type` is laid over `arguments`; `types` lists other types it runs as they are, `request` included (`attach` works). When several match, `F5` asks which and remembers it; *Debug: Select and Start Debugging* asks again. A type the adapter cannot take as it is gets an `adapt` table, the arguments to send instead, where `${config:key}` is the configuration's value:

```toml
types = ["node-terminal"]

[debugger.adapt.node-terminal]   # VS Code's terminal launch, as a shell command
type = "pwa-node"
request = "launch"
runtimeExecutable = "/bin/sh"
runtimeArgs = ["-c", "${config:command}"]
console = "integratedTerminal"
```

See the NestJS and Node debuggers in `extensions/typescript/extension.toml`.

### `[[test]]`

A play mark in the gutter beside each test of a test file; clicking it offers Run (in a terminal) and Debug.

```toml
[[test]]
name = "Jest"
languages = ["typescript", "javascript"]
files = ["*.spec.ts", "*.test.ts"]   # one `*` allowed
activation = ["package.json#jest"]
pattern = """^\\s*(?:describe|it|test)\\s*\\(\\s*'(?P<name>[^']*)'"""
command = ["npx", "jest", "{file}", "-t", "{name}"]
debug_type = "node-terminal"
```

`pattern` runs on each line; its `name` group is the test's title (for alternatives, the first of `name2`, `name3`... that matched). In `command`, `{file}` is the file's path and `{name}` the title as a regex. Debug starts the project's debugger with a launch configuration of type `debug_type` whose `command` is that command line.

### `[[file_type]]`

The language for files whose names GtkSourceView does not know.

```toml
[[file_type]]
language = "sh"                  # a GtkSourceView language id
patterns = [".env", ".env.*", "*.env"]
```

### `[[color]]`

Color swatches in the gutter for a color format; clicking one opens a color picker.

```toml
[[color]]
languages = ["css"]
pattern = '#(?P<hex>[0-9a-fA-F]{6})\b'
write = "#{rr}{gg}{bb}"          # how a picked color is written back
write_alpha = "#{rr}{gg}{bb}{aa}"  # the same, when it is not opaque
```

The regex's named groups say what was matched: `hex`, `argb`, `r` `g` `b` (0 to 255), `h` `s` `l`, `a` (0 to 1 or a percentage), `a255`, or `name` (looked up in a `[color.names]` table of `name = "#rrggbb"`); a group called `skip` that matches means "not a color". In `write`, `{RR}` `{GG}` `{BB}` `{AA}` are upper-case hex, `{rr}` and so on lower-case, `{r}` `{g}` `{b}` `{A}` 0 to 255, and `{a}` 0 to 1.

## When something does not work

Errors in a manifest show as a toast when extensions load. A language server's state shows in the status bar (*starting*, *failed* with the reason), and Settings lists every server with whether Fern found it.
