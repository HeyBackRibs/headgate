# Multi-Provider Support: xAI Grok, Anthropic & OpenAI-Compatible

HeadGate supports pluggable LLM backends while keeping deterministic preflight checks, policy evaluation, findings ledger validation, and fail-closed `headgate/gate` enforcement identical across providers.

## Supported Providers

| Provider (`provider`) | API Surface | Trivial / Standard Model | Complex Model | Key Environment / Secret |
| --- | --- | --- | --- | --- |
| `xai` | xAI **Responses API** (`POST /v1/responses`) | `grok-4.3` | `grok-4.7` | `XAI_API_KEY` / `HEADGATE_XAI_API_KEY` |
| `anthropic` | Anthropic Messages API + `claude-code-action` deep lane | `claude-sonnet-4-6` | `claude-opus-4-6` | `ANTHROPIC_API_KEY` / `HEADGATE_ANTHROPIC_API_KEY` |
| `openai-compatible` | Chat Completions (`/v1/chat/completions`) | `gpt-5.4` (or `model` override) | `gpt-5.4` (or `model` override) | `OPENAI_API_KEY` / `HEADGATE_OPENAI_API_KEY` |

---

## Using HeadGate with xAI Grok

HeadGate's xAI adapter targets the **Responses API** (`/v1/responses`) directly with zero external npm dependencies:

- **Diff privacy by default:** Requests send `store: false` so repository code and diffs are not retained server-side on xAI after completion (set `HEADGATE_XAI_STORE=true` only if you want server-side storage).
- **Deterministic temperature:** Sets `temperature: 0` and validates `status !== 'incomplete'` so truncated responses fail closed rather than posting partial reviews.
- **Cost-aware tiering:** `headgatectl budget-plan --provider xai` routes small/standard diffs to `grok-4.3` and large/complex diffs (>3,000 lines) to `grok-4.7` (overridable via `model:` in `.headgate.yml` or `--model-override`).

### 1. Local Review Demo (30 Seconds)

Run completely offline first (Rust preflight + xAI Grok budget plan):

```sh
node scripts/headgate-local-review.js --sample --dry-run
```

Run live against the xAI Responses API using your key from `console.x.ai`:

```sh
XAI_API_KEY=your_key node scripts/headgate-local-review.js --sample --provider xai
```

Review your own staged changes or a git diff range locally:

```sh
XAI_API_KEY=your_key node scripts/headgate-local-review.js --staged --provider xai
XAI_API_KEY=your_key node scripts/headgate-local-review.js --diff-range main..HEAD --provider xai --model grok-4.7
```

### 2. GitHub Actions Setup with xAI Grok

In your target repository:

1. Add `provider: xai` to `.headgate.yml` (optional `model: grok-4.7` to pin a specific model across all tiers).
2. Set repository/org secrets:
   - `HEADGATE_APP_ID`
   - `HEADGATE_APP_PRIVATE_KEY`
   - `HEADGATE_XAI_API_KEY`
3. Copy `templates/workflows/*.yml` into `.github/workflows/`.

`review.yml` automatically routes all review complexities through `run-fast-review.js` when `provider != 'anthropic'`, keeping `HEADGATE_ANTHROPIC_API_KEY` optional.

---

## Using OpenAI-Compatible Endpoints (OpenAI, OpenRouter, vLLM, Ollama)

Configure `.headgate.yml`:

```yaml
provider: openai-compatible
model: qwen-2.5-coder-32b
```

And set `HEADGATE_OPENAI_API_KEY` plus optional `OPENAI_BASE_URL` (or `HEADGATE_OPENAI_BASE_URL`), e.g. `https://openrouter.ai/api/v1` or `http://localhost:11434/v1`.

---

## Provider Resolution Priority

When `HEADGATE_PROVIDER` or `.headgate.yml` `provider` is omitted:

1. Explicit `workflow_call` / `workflow_dispatch` `provider` input or `HEADGATE_PROVIDER` env var
2. Base-branch `.headgate.yml` `provider:` field
3. Model name prefix (`grok-*` → `xai`, `claude-*` → `anthropic`)
4. Configured secret/env key (`XAI_API_KEY` → `xai`, `ANTHROPIC_API_KEY` → `anthropic`, `OPENAI_API_KEY` → `openai-compatible`)
