# Custom Prompt Guide

MosaicTerm supports six prompt styles with variable substitution and custom segment definitions.

---

## Prompt Styles

Set the style in `~/.config/mosaicterm/config.toml`:

```toml
[prompt]
style = "minimal"  # classic | minimal | powerline | starship | ohmyzsh | custom
```

| Style | Appearance |
|-------|-----------|
| `classic` | `(envs) user@host:~/workspace$ [main +2 !1]` using `terminal.prompt_format` |
| `minimal` | Same `terminal.prompt_format` base, with env contexts and git suffix (default) |
| `powerline` | Colored segments with Powerline arrow separators |
| `starship` | Colored path/git/context segments with icons and trailing `❯` |
| `ohmyzsh` | `(envs) user@host ~/workspace (branch*) >` |
| `custom` | User-defined segments (see below) |

`classic` and `minimal` use `[terminal].prompt_format` (default `$USER@$HOSTNAME:$PWD$` with a trailing space), prepending active environment contexts and appending git status when present.

## Template Variables

Available in `terminal.prompt_format` (used by classic/minimal) and custom segment `content` fields:

| Variable | Description | Example |
|----------|-------------|---------|
| `$USER` | Current username | `ddaniels` |
| `$HOSTNAME` | System hostname | `macbook-pro` |
| `$PWD` | Current directory (with `~` for home) | `~/workspace` |
| `$HOME` | Home directory path | `/Users/ddaniels` |
| `$SHELL` | Current shell path | `/bin/zsh` |
| `$GIT_BRANCH` | Git branch name | `main` |
| `$GIT_STATUS` | Git status summary | `main +2 !3 ?1` |
| `$VENV` | Python venv/conda name | `myproject` |
| `$NODE_VERSION` | Node.js version (nvm) | `18.20.0` |
| `$RUBY_VERSION` | Ruby version (rbenv/rvm) | `3.2.0` |
| `$DOCKER` | Docker context | `default` |
| `$KUBE` | Kubernetes context | `production` |

Use `$$` to escape the basic variables (e.g., `$$USER` renders as literal `$USER`).

## Basic Prompt Format

The `terminal.prompt_format` string is used by **Classic** and **Minimal** styles for the main prompt text:

```toml
[terminal]
prompt_format = "$USER@$HOSTNAME:$PWD$ "
```

### Examples

```toml
# Standard Unix
prompt_format = "$USER@$HOSTNAME:$PWD$ "
# Output: ddaniels@macbook-pro:~/workspace$

# Minimalist
prompt_format = "$PWD > "
# Output: ~/workspace >

# With emoji
prompt_format = "🚀 $PWD ▸ "
# Output: 🚀 ~/workspace ▸

# Simple dollar sign
prompt_format = "$ "
# Output: $
```

The prompt is rendered as a single bounded line so long paths leave room for command input. When connected to a remote/container shell, MosaicTerm displays the prompt reported by that shell instead.

## Custom Segments

For full control, use `style = "custom"` with segment definitions. Each segment has:

| Field | Type | Description |
|-------|------|-------------|
| `content` | string | Text with variable substitution |
| `fg` | string (optional) | Foreground color as `"#RRGGBB"` |
| `bg` | string (optional) | Background color as `"#RRGGBB"` |
| `bold` | bool (optional) | Bold text, default `false` |
| `condition` | string (optional) | Only show when condition is met |

### Conditions

| Condition | Shown when |
|-----------|------------|
| `"git"` | Inside a git repository |
| `"venv"` | Python venv is active |
| `"conda"` | Conda env is active |
| `"node"` | nvm Node.js is active |
| `"docker"` | Docker context is set |

If a segment has no condition, it always shows. Custom segments are joined with spaces, and if no segments are shown the prompt falls back to the Minimal style.

### Example: Developer Prompt

```toml
[prompt]
style = "custom"

[[prompt.segments]]
content = "$USER@$HOSTNAME"
fg = "#00D2D2"
bold = true

[[prompt.segments]]
content = "$PWD"
fg = "#50B4FF"
bold = true

[[prompt.segments]]
content = "($GIT_BRANCH)"
fg = "#C8C8FF"
condition = "git"

[[prompt.segments]]
content = "($VENV)"
fg = "#FFC864"
condition = "venv"

[[prompt.segments]]
content = "> "
fg = "#64DC64"
bold = true
```

### Example: Minimal Git-Aware

```toml
[prompt]
style = "custom"

[[prompt.segments]]
content = "$PWD"
fg = "#50B4FF"
bold = true

[[prompt.segments]]
content = "$GIT_BRANCH"
fg = "#96DC96"
condition = "git"

[[prompt.segments]]
content = "❯ "
fg = "#64DC64"
```

### Example: Powerline-Style Custom

```toml
[prompt]
style = "custom"

[[prompt.segments]]
content = " $USER "
fg = "#FFFFFF"
bg = "#3C3C64"
bold = true

[[prompt.segments]]
content = " $PWD "
fg = "#FFFFFF"
bg = "#2472C8"
bold = true

[[prompt.segments]]
content = " $GIT_BRANCH "
fg = "#FFFFFF"
bg = "#288C3C"
condition = "git"

[[prompt.segments]]
content = " "
fg = "#B4B4C8"
```

## Style Details

### Classic / Minimal

Renders: `(envs) <terminal.prompt_format> [git]`

- Environment contexts shown before the main prompt
- Main prompt from `terminal.prompt_format` (default `user@host:path$` with a trailing space)
- Git status in brackets after the main prompt

### Powerline

Renders: ` env ` ` path ` ` git `

- Colored background segments with Powerline arrow separators
- White text on colored backgrounds
- Git segment: green background for clean, orange for dirty
- Requires a Nerd Font for arrow glyphs

### Starship

Renders: `path git env1 env2 ❯`

- Path in blue, bold
- Git in green (clean) or red (dirty)
- Environment contexts with icons (Python, Node, Ruby, Rust, Go, Java, Docker, Kubernetes, AWS, Terraform)
- Trailing `❯` in green

### OhMyZsh

Renders: `(envs) user@host path (branch*) >`

- Environments in yellow
- User@host in cyan, bold
- Path in blue, bold
- Git branch with `*` for dirty repos
- Trailing `>` in green, bold

## Font Recommendations

For the best experience with all prompt styles:

- **JetBrains Mono** (default) -- excellent monospace font
- **JetBrainsMono Nerd Font** -- includes Powerline arrows and icons
- **Fira Code** -- ligature support
- **Cascadia Code** -- modern Microsoft font

Powerline styles require a font with the Powerline arrow glyph. Install any [Nerd Font](https://www.nerdfonts.com/) and set it in your config:

```toml
[ui]
font_family = "JetBrainsMono Nerd Font"
```

## Dynamic Updates

The prompt automatically updates when you:
- Change directories (`cd`, `pushd`, `popd`, `z`)
- Activate/deactivate environments
- Switch git branches
- Enter or exit an SSH or container session

## Related Documentation

- [Configuration Reference](CONFIGURATION.md) -- all config options
- [Theming Guide](THEMING.md) -- color customization
