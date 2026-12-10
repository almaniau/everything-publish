# Vendored ECC subset

Files copied unchanged from https://github.com/affaan-m/ECC at commit 4adeee6 (MIT, see LICENSE):

- `commands/plan.md` -> `/ecc:plan`
- `skills/tdd-workflow/` -> `/ecc:tdd-workflow`

Deliberately excluded: hooks, agents, MCP configs, and scripts. Nothing here executes code.
Declared in `.claude/settings.json` (project scope); loads at session start.
