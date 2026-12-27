# Herdr Usage

How much quota is left on each AI account your running agents use, at the right end of Herdr's status bar: the agent's icon and each window's share left ("5h 62% · 7d 17%"), coloured as it runs out. Click a provider for a popup with every limit, when it resets, paid credit past the limits, and the last seven days: how much of the weekly limit each day used, what it cost at API prices, where the money went (long contexts, tool output, cache misses) and the costliest sessions, with a tab for every installed agent's account.

It covers Claude, Codex, Antigravity/Gemini, Grok, OpenCode Go, Copilot, Cursor, OpenRouter, DeepSeek, Pi and Amp, and reads their usage itself, with no server.

It's two parts: the `herdr-usage` program, which reads everything and runs on any machine, and a Herdr mod that draws it. Without the Herdr app (a server with only herdr-core), the program alone gives [herdr-mobile](https://github.com/XicuM/herdr-mobile) the usage and the agents it can start there, and prints it in a terminal.

![Herdr Usage](preview.png)

## Install

```sh
git clone https://github.com/XicuM/herdr-usage.git
herdr-usage/install.sh
```

That puts the program in `~/.local/bin` (the release's, for Linux and macOS on x86_64 and arm64, else a build with [Rust](https://rustup.rs) 1.89 or later) and, where the Herdr app is, its mod in `~/.config/herdr-app/mods`. Run it on each machine whose agents you use; to update, `git pull` and run it again. On a machine without the app you're done.

With the Herdr app, in your layout (`herdr-app do layout.clone '{"name":"main","as":"my-main"}'` first if you use one of Herdr's own layouts), make the status row hold `workspace-status` and `herdr-usage`:

```json
{ "id": "status-row", "type": "row", "size": { "px": 28 }, "resizable": false, "children": [
  { "id": "status", "type": "block", "size": { "weight": 1 }, "content": { "mod": "workspace-status" } },
  { "id": "usage", "type": "block", "size": { "weight": 1 }, "content": { "mod": "herdr-usage" } } ] }
```

The mod sizes its own block to its text. It doesn't hot-reload; switch layouts away and back after an update.

## In a terminal

```sh
herdr-usage                            # every account found here
herdr-usage read claude codex --json   # { provider: { at, usage, limitsAt, failed } }
herdr-usage insights claude            # the last seven days, as JSON
herdr-usage agents --json              # the agents installed here: [{ key, name, installed, run }]
```

Everything that asks shares one reading, kept for 30 seconds in `~/.local/state/herdr-usage` (numbers only, never a token), and each slow source is asked only every two to five minutes, however many ask.

## What you see

- **The bar**: one group per provider of the agents running now, in the agents' order. Several agents on one account share one group. Each limit is a short label and the percent **left**. The share is green below 75% used, amber from 75%, red from 90%. Amber and red also add the time to reset (`· 2d 10h`).
- **Honest states**: a provider that fails keeps its last good reading, dimmed, with `!` and its age. A window whose reset time has passed shows `—`, never a guessed 0%. A reading over 15 minutes old is dimmed.
- **The popup**: flat like Herdr's menus. The provider's name is in larger, lighter text with its icon, beside its plan and the reading's age. Every limit has its label, detail, reset and share left, with a bar. Extra usage and credits get a row without a bar. Antigravity's Claude and GPT tiers are one row. A reset line appears when Claude or Codex offers a usage-limit reset. At the bottom, one tab per provider: the running ones first, then the other installed agents', dimmed and read when picked. Tabs wrap onto another row instead of being cropped.
- **Insights**, for Claude, Codex, Grok, OpenCode and Antigravity: the last seven days under the limits. Daily bars show how much of the weekly limit each day used (Codex from its logs; the others from readings kept from now on), or each day's cost at API prices, with today's prompts. **Where the money went** prices every call by model and token type (fresh input, cache writes, cache reads, output) and shows the share of the week's cost spent on contexts over 200k, on tool output (its first read and every re-read until a compaction, naming the costliest tools) and on cache misses (after idle or rewritten). Claude, Codex and Antigravity are priced from Anthropic's, OpenAI's and Google's API price lists; Grok and OpenCode use the cost they record. **Costliest sessions** lists the top three, with their average context and compactions.
- **Today's and the week's spend** (providers without insights): two lines, `Today: 1.2M tokens · 51 prompts · $3.40` and `7 days: 4.5M tokens · 510 prompts`, where the source records it. OpenCode and Pi show tokens over seven days; OpenRouter adds week and month dollars.
- **Spend-only providers**: OpenCode without a Go key and Pi have no limits; the bar shows `today 240k` and the popup shows today and the week.

## Providers

| Provider | Limits | Tokens, prompts and spend |
| --- | --- | --- |
| Claude | `claude` CLI `get_usage` (5-hour, weekly, per-model weekly); falls back to the OAuth usage endpoint | `~/.claude/projects/**/*.jsonl` |
| Codex | `codex app-server` `account/rateLimits/read` (all limit groups); falls back to `wham/usage` then its logs | `~/.codex/sessions/**/*.jsonl` |
| Antigravity | `agy -p /usage --output-format json`, run from `/` | `~/.gemini/antigravity-cli/brain`, `~/.gemini/tmp` |
| Grok | `~/.grok/auth.json` → `cli-chat-proxy.grok.com/v1/billing` | `~/.grok/sessions/**/updates.jsonl` |
| OpenCode Go | `$HERDR_USAGE_OPENCODE_GO_KEY`, else the key in OpenCode's database or auth files → `opencode.ai/zen/go/v1/usage` | OpenCode's database: today and 7 days |
| Copilot | `hosts.json`, `gh auth token` or `$GITHUB_TOKEN` → `copilot_internal/user` | none |
| Cursor | `~/.cursor/auth.json` or `credentials.json` → `cursor.sh/api/usage` | none |
| OpenRouter | key file or `$OPENROUTER_API_KEY` → `auth/key` and `/credits` | daily, weekly and monthly spend |
| DeepSeek | key file or `$DEEPSEEK_API_KEY` → `user/balance` | none |
| Pi | none | `~/.pi/agent/sessions/**/*.jsonl`, today and 7 days |
| Amp | `amp usage` credit pools | its token total and recorded cost |

## What it runs

- The `claude` CLI, briefly, every 2 minutes, and the `codex` app-server, briefly, every 5 minutes. They use their own sign-ins and talk to Anthropic and OpenAI. No prompt is sent and no turn is started.
- If a CLI is missing or fails, it falls back to the provider's own official-client endpoint, using the token already in `~/.claude/.credentials.json` or `~/.codex/auth.json`. Tokens are only put in a request header; they are never printed, logged or stored.
- HTTPS requests to the usage endpoints above, at most every 5 minutes (Anthropic's fallback every 2 minutes).
- It reads transcripts and OpenCode's database itself, read-only, so it never creates an empty `opencode.db`.
- `agy` every 5 minutes while Antigravity is running, from `/`, so no project's MCP servers or instructions load. `amp usage` every 5 minutes. `gh auth token` only when no Copilot token file exists.
- The last eight days of transcripts when a popup tab with insights is shown, at most every 5 minutes.
- It reads the agents' transcripts and local databases, but passes on numbers only (counts, tokens, times, model ids), plus project folder names and tool names for the insights.
- Environment overrides: `HERDR_USAGE_CLAUDE_BIN`, `HERDR_USAGE_CODEX_BIN`, `HERDR_USAGE_OPENCODE_GO_KEY`, `HERDR_USAGE_OPENCODE_GO_ORG`, `HERDR_USAGE_OPENCODE_GO_AUTH`.

Note: `get_usage` and `account/rateLimits/read` are internal interfaces, and several fallback endpoints are undocumented. They can change without notice. The CLI path is used first where it works.

## Development

```sh
cargo test                                  # the program
npm test                                    # the mod: node --test, no dependencies
herdr-app check mods/herdr-usage
./install.sh                                # a build of this checkout, when its version has no release
```

The program is in `src/`: `sources.rs` reads, `parse.rs` says what the answers mean, `turns.rs` and `insights.rs` are the last seven days, `store.rs` the shared readings and their locks. In the mod, `usage.js` is display rules with no Herdr imports, and `main.js` runs the program and draws. To release, set the version in `Cargo.toml` and push the tag `v<version>`.

[RECIPE.md](RECIPE.md) is the full behaviour and design brief.

## Credits

How the CLIs are asked, and several ideas — per-model windows, explicit stale and passed-reset states, the OpenCode store dedupe — are adapted from [nozikov/herdr-usage-limits](https://github.com/nozikov/herdr-usage-limits) (MIT). The approach for Claude's `get_usage` comes from [jmalicki/herdr-mod-ai-usage](https://github.com/jmalicki/herdr-mod-ai-usage) (MIT). The rest comes from herdr-bridge's `usage.rs`.

## License

[GPL-3.0-or-later](LICENSE)
