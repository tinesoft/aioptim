#!/bin/bash

# Exit immediately on error, treat unset variables as an error, and fail if any command in a pipeline fails.
set -euo pipefail

# Function to run a command and show logs only on error
run_command() {
    local command_to_run="$*"
    local output
    local exit_code
    
    # Capture all output (stdout and stderr)
    output=$(eval "$command_to_run" 2>&1) || exit_code=$?
    exit_code=${exit_code:-0}
    
    if [ $exit_code -ne 0 ]; then
        echo -e "\033[0;31m[ERROR] Command failed (Exit Code $exit_code): $command_to_run\033[0m" >&2
        echo -e "\033[0;31m$output\033[0m" >&2
        
        exit $exit_code
    fi
}

# Install every Claude Code plugin enabled in the project's .claude/settings.json.
# The ~/.claude volume is shared across projects, but project-scoped plugins are
# registered per project path, so they must be (re)installed for this project
# (no-op when already installed). Failures only warn, they don't abort setup.
install_claude_plugins() {
    local claude_bin="$HOME/.local/bin/claude"
    local settings=".claude/settings.json"
    local marketplace plugin

    [ -f "$settings" ] || return 0

    # Register extra marketplaces first, so plugins from them can be resolved
    jq -r '.extraKnownMarketplaces // {} | to_entries[] | .value.source
           | if .source == "github" then .repo else (.url // .path // empty) end' "$settings" |
    while read -r marketplace; do
        "$claude_bin" plugin marketplace add "$marketplace" >/dev/null 2>&1 \
            || echo -e "\033[0;33m[WARN] Could not add marketplace: $marketplace\033[0m" >&2
    done

    jq -r '.enabledPlugins // {} | to_entries[] | select(.value == true) | .key' "$settings" |
    while read -r plugin; do
        if "$claude_bin" plugin install "$plugin" --scope project >/dev/null 2>&1; then
            echo "   - $plugin"
        else
            echo -e "\033[0;33m[WARN] Could not install plugin: $plugin (run: claude plugin install $plugin --scope project)\033[0m" >&2
        fi
    done
}

# Fixing permissions on folders that are mounted as volumes
# This is necessary because Docker creates these folders with root ownership by default,
# which leads to permission issues when the container user (node) tries to access them.

echo -e "\n⚙️ Fixing permissions on 'node_modules' folder..."
run_command "sudo chown -R node:node node_modules"

echo -e "\n⚙️ Fixing permissions on AI agents' config folders..."
run_command "sudo chown -R node:node ~/.cache"
run_command "sudo chown -R node:node ~/.claude"
run_command "sudo chown -R node:node ~/.codex"
# Docker also creates the parents of a mounted folder as root: Claude and opencode write there too
run_command "sudo chown node:node ~/.local ~/.local/share"
run_command "sudo chown -R node:node ~/.local/share/opencode"
echo "✅ Done"

# Installing project's dependencies

echo -e "\n📦 Installing PNPM dependencies..."
if [ -f pnpm-lock.yaml ]; then
  run_command "pnpm run ci"
elif [ -f package.json ]; then
  run_command "pnpm install"
fi
echo "✅ Done"

echo -e "\n📸 Installing cargo-insta (accepts snapshot changes: cargo insta review)..."
run_command "cargo install cargo-insta --locked"
echo "✅ Done"

echo -e "\n🤖 Installing Claude CLI..."
run_command "curl -fsSL https://claude.ai/install.sh | bash"
echo "✅ Done"

echo -e "\n🤖 Installing Codex CLI..."
# The installer prompts on /dev/tty ("Start Codex now?"), which would block the build
run_command "curl -fsSL https://chatgpt.com/codex/install.sh | CODEX_NON_INTERACTIVE=1 sh"
run_command "PATH=\"$HOME/.local/bin:$PATH\" codex --version"
echo "✅ Done"

echo -e "\n🤖 Installing opencode CLI..."
run_command "curl -fsSL https://opencode.ai/v2/install | bash"
run_command "PATH=\"$HOME/.opencode/bin:$PATH\" opencode --version"
echo "✅ Done"

echo -e "\n🧩 Installing Claude Code plugins enabled in .claude/settings.json..."
install_claude_plugins
echo "✅ Done"

echo -e "\n🎨 Installing JetBrains Mono font..."
run_command "curl -fsSL https://raw.githubusercontent.com/JetBrains/JetBrainsMono/master/install_manual.sh | bash"
echo "✅ Done"

echo -e "\n🎤 Installing SoX for audio recording (in order to use '/voice' in Claude Code)..."
run_command "sudo apt-get update"
run_command "sudo apt-get install -y sox"
echo "✅ Done"

echo -e "\n🎞️ Installing ImageMagick (joins the README's demo GIFs: tools/scripts/screenshots.mjs)..."
run_command "sudo apt-get install -y imagemagick"
run_command "magick -version" # version 7: older ones only have 'convert'
echo "✅ Done"

echo -e "\n💰 Installing RTK (for Tokenomics)..."
run_command "curl -fsSL https://raw.githubusercontent.com/rtk-ai/rtk/refs/heads/master/install.sh | sh"
run_command "RTK_TELEMETRY_DISABLED=1 rtk init -g --auto-patch" #init for Claude Code
echo "✅ Done"

# Cleaning up apt cache to reduce image size

echo -e "\n🧹 Cleaning cache..."
run_command "sudo apt-get autoclean"
run_command "sudo apt-get clean"

# Setting up useful shell aliases
echo -e "\n🔧 Setting up shell aliases..."
{
  echo ""
  echo "# Useful aliases added by devcontainer setup"
  echo "alias ll='ls -la'"
  echo "alias cl='claude'"
  echo "alias cc='claude --continue'"
  echo "alias cr='claude --resume'"
  echo "alias cch='claude --chrome'"
} >> ~/.bashrc
echo "✅ Done"

echo "✅ Setup completed. Happy coding! 🚀"
echo
echo 
echo "------------------------------------------------------------------------------"
echo "⏭️ Recommended next steps: "
echo "   - Run \`npx nx graph\` to visualize the projects in this workspace.        "
echo "------------------------------------------------------------------------------"
