# Grok & Multi-Provider Integration

[`.github/headgate/scripts/run-fast-review.js`](../.github/headgate/scripts/run-fast-review.js) routes review prompts across zero-dependency HTTPS adapters:

| Provider | Default Models | Endpoint & Privacy | Auth Env / Secret |
| :--- | :--- | :--- | :--- |
| `xai` (default) | `grok-4.3` (light), `grok-4.7` (full) | `POST /v1/responses` with `store: false` | `XAI_API_KEY` |
| `anthropic` | `claude-sonnet-4-6`, `claude-opus-4-6` | `POST /v1/messages` | `ANTHROPIC_API_KEY` |
| `openai-compatible` | `gpt-5.4` (`HEADGATE_MODEL` / `--model`) | `HEADGATE_OPENAI_BASE_URL` / `OPENAI_BASE_URL` `/v1/chat/completions` | `OPENAI_API_KEY` |

## Resolution Priority & Local Runs
- **Precedence:** CLI `--provider` > `HEADGATE_PROVIDER` env var > base `.headgate.yml` `provider` > default `xai`.
- **Sample dry run (no keys):** `node scripts/headgate-local-review.js --sample --dry-run`
- **Local staged/branch review:** `XAI_API_KEY=... node scripts/headgate-local-review.js --provider xai`
- **Custom OpenAI endpoint:** `HEADGATE_OPENAI_BASE_URL=https://... OPENAI_API_KEY=... node scripts/headgate-local-review.js --provider openai-compatible`
- **GitHub Actions:** Configure `XAI_API_KEY`, `ANTHROPIC_API_KEY`, or `OPENAI_API_KEY` as repository/org secrets passed into reusable workflow callers.
